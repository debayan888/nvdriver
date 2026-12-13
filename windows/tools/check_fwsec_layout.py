#!/usr/bin/env python3
"""Compile layout facts from a supplied NVIDIA open-source reference checkout.

No reference headers/firmware are copied into this repository. The declarations
and temporary C probe are used only for an offline ABI check, never driver code.
"""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TYPES = (
    "FALCON_APPLICATION_INTERFACE_HEADER_V1",
    "FALCON_APPLICATION_INTERFACE_ENTRY_V1",
    "FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3",
    "FWSECLIC_READ_VBIOS_DESC",
    "FWSECLIC_FRTS_REGION_DESC",
    "FWSECLIC_FRTS_CMD",
)
CHECKS = {
    "FWSEC_V3_IMEM_VIRTUAL_OFFSET": "offsetof(FALCON_UCODE_DESC_V3, IMEMVirtBase)",
    "FALCON_APP_IFACE_HDR_BYTES": "sizeof(FALCON_APPLICATION_INTERFACE_HEADER_V1)",
    "FALCON_APP_IFACE_ENTRY_BYTES": "sizeof(FALCON_APPLICATION_INTERFACE_ENTRY_V1)",
    "FALCON_DMEM_MAPPER_BYTES": "sizeof(FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3)",
    "FALCON_DMEM_INIT_CMD_OFFSET": "offsetof(FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3, init_cmd)",
    "FWSEC_READ_VBIOS_DESC_BYTES": "sizeof(FWSECLIC_READ_VBIOS_DESC)",
    "FWSEC_FRTS_CMD_BYTES": "sizeof(FWSECLIC_FRTS_CMD)",
    "FWSEC_FRTS_REGION_SIZE_4K": "FWSECLIC_FRTS_REGION_SIZE_1MB_IN_4K",
    "FWSEC_CMD_FRTS": "FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3_CMD_FRTS",
    "FWSEC_CMD_SB": "FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3_CMD_SB",
}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--open-gpu-root", type=Path, required=True)
    parser.add_argument("--cc", default="cc")
    args = parser.parse_args()
    source = args.open_gpu_root / "src/nvidia/src/kernel/gpu/vbios/arch/turing/kern_vbios_tu102.c"
    public = source.read_text()
    declarations = []
    for name in TYPES:
        match = re.search(r"typedef\s+struct\s*\{[^{}]*\}\s*" + name + r"\s*;", public)
        if match is None:
            raise SystemExit(f"Reference declaration not found: {name}")
        declarations.append(match.group())
    vbios_source = args.open_gpu_root / "src/nvidia/src/kernel/gpu/vbios/kern_vbios.c"
    vbios = vbios_source.read_text()
    for name in ("FALCON_UCODE_DESC_HEADER", "FALCON_UCODE_DESC_V3"):
        match = re.search(r"typedef\s+struct\s*\{[^{}]*\}\s*" + name + r"\s*;", vbios)
        if match is None: raise SystemExit("Reference declaration not found: " + name)
        declarations.append(match.group())
    for macro in (
        "FWSECLIC_FRTS_REGION_SIZE_1MB_IN_4K",
        "FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3_CMD_FRTS",
        "FALCON_APPLICATION_INTERFACE_DMEM_MAPPER_V3_CMD_SB",
    ):
        match = re.search(r"^#define\s+" + macro + r"\s+\((0x[0-9a-fA-F]+|\d+)\)\s*$", public, re.M)
        if match is None:
            raise SystemExit(f"Reference constant not found: {macro}")
        declarations.append(f"#define {macro} {match[1]}")
    c = "#include <stdint.h>\n#include <stddef.h>\n#include <stdio.h>\n"
    c += "typedef uint8_t NvU8; typedef uint16_t NvU16; typedef uint32_t NvU32; typedef uint64_t NvU64;\n"
    c += "typedef NvU32 bios_U032; typedef NvU16 bios_U016; typedef NvU8 bios_U008;\n"
    c += "\n".join(declarations) + "\nint main(void) {\n"
    for name, expression in CHECKS.items():
        c += f'printf("{name}=%zu\\n", (size_t)({expression}));\n'
    c += "return 0; }\n"
    with tempfile.TemporaryDirectory(prefix="nvwin-fwsec-layout-") as directory:
        temp = Path(directory)
        (temp / "probe.c").write_text(c)
        subprocess.run([args.cc, "-std=c11", "-Wall", "-Wextra", "-Werror", str(temp / "probe.c"), "-o", str(temp / "probe")], check=True)
        actual = dict(line.split("=", 1) for line in subprocess.check_output([str(temp / "probe")], text=True).splitlines())
    rust = (ROOT / "src/nvidia/src/gpu/fwsec.rs").read_text()
    differences = []
    for name in CHECKS:
        match = re.search(r"\bconst\s+" + name + r"\s*:\s*\w+\s*=\s*(0x[0-9a-fA-F_]+|[\d_]+)\s*;", rust)
        if match is None:
            raise SystemExit(f"Port constant not found: {name}")
        expected = int(match[1].replace("_", ""), 0)
        if int(actual[name]) != expected:
            differences.append({"field": name, "port": expected, "reference": int(actual[name])})
    version = (args.open_gpu_root / "version.mk").read_text().splitlines()[0]
    print(json.dumps({"reference": version, "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(), "v3_source_sha256": hashlib.sha256(vbios_source.read_bytes()).hexdigest(), "port_source_sha256": hashlib.sha256(rust.encode()).hexdigest(), "checked_fields": len(CHECKS), "differences": differences, "passed": not differences}, indent=2))
    return int(bool(differences))


if __name__ == "__main__":
    raise SystemExit(main())
