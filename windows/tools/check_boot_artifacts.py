#!/usr/bin/env python3
"""Compare Ada boot preparation with local public sources, without executing firmware.

Generated public bindata is decoded only into a temporary directory outside the
checkout. Reports contain hashes and sizes, never firmware bytes. Supply pinned
Linux, NVIDIA open-gpu-kernel-modules and nouveau nvfw header references locally.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import zlib

ROOT = Path(__file__).resolve().parents[1]
MAX_ARTIFACT = 16 * 1024 * 1024


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def decode(path: Path, wanted: set[str]) -> dict[str, bytes]:
    decoded = {}
    for section in path.read_text().split("// FUNCTION:")[1:]:
        label = re.search(r'\("([^"]+)"\)', section)
        if not label or label[1] not in wanted:
            continue
        name = label[1]
        if name in decoded:
            raise ValueError(f"duplicate bindata label: {name}")
        declared = re.search(r"DATA SIZE \(bytes\): (\d+)", section)
        array = re.search(r"static BINDATA_CONST (.*?)\[\]\s*=\s*\{([^}]*)\}", section, re.S)
        if not declared or not array:
            raise ValueError(f"missing metadata/array: {name}")
        size = int(declared[1])
        if not 0 < size <= MAX_ARTIFACT:
            raise ValueError(f"unbounded artifact: {name}")
        widths = [width for kind, width in (("NvU64", 8), ("NvU32", 4), ("NvU8", 1)) if kind in array[1]]
        if len(widths) != 1:
            raise ValueError(f"unknown packed width: {name}")
        width = widths[0]
        values = re.findall(r"0x([0-9a-fA-F]+)(?:ULL|UL|U)?", array[2])
        if len(values) * width > MAX_ARTIFACT:
            raise ValueError(f"oversized packed input: {name}")
        packed = b"".join(int(value, 16).to_bytes(width, "little") for value in values)
        if re.search(r"COMPRESSION:\s+YES", section):
            compressed = re.search(r"COMPRESSED SIZE \(bytes\): (\d+)", section)
            if not compressed:
                raise ValueError(f"missing compressed size: {name}")
            length = int(compressed[1])
            if not 0 < length <= len(packed) or len(packed) - length >= width:
                raise ValueError(f"bad compression extent: {name}")
            inflater = zlib.decompressobj(-15)
            data = inflater.decompress(packed[:length], size + 1)
            if not inflater.eof or inflater.unconsumed_tail:
                raise ValueError(f"incomplete/oversized deflate: {name}")
            # Generated bindata removes the gzip header, retaining its CRC32 and
            # ISIZE trailer. Validate both rather than silently ignoring it.
            if len(inflater.unused_data) != 8 or struct.unpack("<II", inflater.unused_data) != (zlib.crc32(data), size):
                raise ValueError(f"bindata CRC/size trailer differs: {name}")
        else:
            if not size <= len(packed) or len(packed) - size >= width:
                raise ValueError(f"bad packed extent: {name}")
            data = packed[:size]
        if len(data) != size:
            raise ValueError(f"decoded size differs: {name}")
        decoded[name] = data
    if set(decoded) != wanted:
        raise ValueError(f"missing bindata labels: {wanted - set(decoded)}")
    return decoded


def booter_wrapper(parts: dict[str, bytes]) -> bytes:
    signature = parts["BINDATA_LABEL_SIG_PROD"]
    tails = [parts["BINDATA_LABEL_" + name] for name in ("PATCH_LOC", "PATCH_SIG", "PATCH_META", "NUM_SIGS", "HEADER_PROD")]
    offsets, end = [], 60 + len(signature)
    for tail in tails:
        offsets.append(end)
        end += len(tail)
    image = parts["BINDATA_LABEL_IMAGE_PROD"]
    size = end + len(image)
    header = struct.pack("<6I", 0x10de, 1, (size + 255) & ~255, 24, end, len(image))
    hs = struct.pack("<9I", 60, len(signature), offsets[0], offsets[1], offsets[2], len(tails[2]), offsets[3], offsets[4], len(tails[4]))
    return header + hs + signature + b"".join(tails) + image


def layout_check(ogkm: Path, nouveau: Path, temp: Path, cc: str) -> dict:
    header = ogkm / "src/nvidia/arch/nvalloc/common/inc/rmRiscvUcode.h"
    public = header.read_text()
    declarations = []
    for name in ("RM_RISCV_DEBUG_BUFFER_DESC", "RM_RISCV_UCODE_DESC"):
        match = re.search(r"typedef\s+struct\s*\{[^{}]*\}\s*" + name + r"\s*;", public)
        if not match:
            raise ValueError(f"public declaration absent: {name}")
        declarations.append(match[0])
    checks = {}
    def size(kind: str, expected: int):
        checks[f"sizeof({kind})"] = expected
    def fields(kind: str, names: list[str]):
        for index, name in enumerate(names):
            checks[f"offsetof({kind},{name})"] = index * 4
    size("struct nvfw_bin_hdr", 24)
    fields("struct nvfw_bin_hdr", ["bin_magic", "bin_ver", "bin_size", "header_offset", "data_offset", "data_size"])
    size("struct nvfw_hs_header_v2", 36)
    fields("struct nvfw_hs_header_v2", ["sig_prod_offset", "sig_prod_size", "patch_loc", "patch_sig", "meta_data_offset", "meta_data_size", "num_sig", "header_offset", "header_size"])
    fields("struct nvfw_hs_load_header_v2", ["os_code_offset", "os_code_size", "os_data_offset", "os_data_size", "num_apps", "app"])
    checks["sizeof(((struct nvfw_hs_load_header_v2*)0)->app[0])"] = 8
    fields("RM_RISCV_UCODE_DESC", ["version", "bootloaderOffset", "bootloaderSize", "bootloaderParamOffset", "bootloaderParamSize", "riscvElfOffset", "riscvElfSize", "appVersion", "manifestOffset", "manifestSize", "monitorDataOffset", "monitorDataSize", "monitorCodeOffset", "monitorCodeSize", "bIsMonitorEnabled", "swbromCodeOffset", "swbromCodeSize", "swbromDataOffset", "swbromDataSize", "fbReservedSize", "bSignedAsCode", "bIsSmp", "bIsPlicEnabled", "numDebugBuffers", "debugBufferDescs"])
    size("RM_RISCV_DEBUG_BUFFER_DESC", 8)
    # Stub only scalar typedefs needed by these actual external header declarations.
    (temp / "core").mkdir()
    (temp / "core/os.h").write_text("#include <stdint.h>\ntypedef uint32_t u32;\n")
    c = '#include <stdint.h>\n#include <stddef.h>\n#include <stdio.h>\ntypedef uint32_t NvU32;\n'
    c += '#include "fw.h"\n#include "hs.h"\n' + '\n'.join(declarations)
    c += '\nint main(void) {\n'
    for expression in checks:
        c += f'printf("%zu\\n", (size_t)({expression}));\n'
    c += 'return 0; }\n'
    (temp / "layout.c").write_text(c)
    subprocess.run([cc, "-std=c11", "-Wall", "-Wextra", "-Werror", "-I", str(temp), "-I", str(nouveau), str(temp / "layout.c"), "-o", str(temp / "layout")], check=True)
    actual = [int(value) for value in subprocess.check_output([str(temp / "layout")], text=True).splitlines()]
    if actual != list(checks.values()):
        raise ValueError("public layout facts differ from parser's documented offsets")
    rust = (ROOT / "src/nvidia/src/gpu/boot_artifacts.rs").read_text()
    for name, expected in [("RISCV_V5_DESCRIPTOR_BYTES", 84), ("RISCV_V6_DESCRIPTOR_BYTES", 92), ("RISCV_V7_DESCRIPTOR_BYTES", 96), ("RISCV_DEBUG_DESCRIPTOR_BYTES", 8)]:
        match = re.search(r"pub const " + name + r": usize = (\d+);", rust)
        if not match or int(match[1]) != expected:
            raise ValueError(f"Rust descriptor prefix differs: {name}")
    return {"public_c_layout_facts": len(checks), "rust_prefix_constants": 4,
            "reference_header_sha256": {str(path): digest(path) for path in (header, nouveau / "fw.h", nouveau / "hs.h")}}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux-root", type=Path, required=True)
    parser.add_argument("--open-gpu-root", type=Path, required=True)
    parser.add_argument("--nouveau-headers", type=Path, required=True)
    parser.add_argument("--cc", default="cc")
    args = parser.parse_args()
    linux, ogkm, nouveau = (path.resolve() for path in (args.linux_root, args.open_gpu_root, args.nouveau_headers))
    if ogkm.is_relative_to(ROOT) or nouveau.is_relative_to(ROOT):
        raise ValueError("reference headers/artifacts must remain outside the driver repository")
    settings = os.environ.copy()
    settings["RUSTUP_TOOLCHAIN"] = "1.100.1"
    settings["CARGO_TARGET_DIR"] = str(ROOT / "target/boot-artifacts-parity")
    settings.pop("RUSTFLAGS", None)
    settings.pop("CARGO_ENCODED_RUSTFLAGS", None)
    external, sources = [], []
    with tempfile.TemporaryDirectory(prefix="nvwin-boot-artifacts-") as directory:
        temp = Path(directory)
        if temp.resolve().is_relative_to(ROOT):
            raise ValueError("temporary vendor data must remain outside the repository; change TMPDIR")
        layout = layout_check(ogkm, nouveau, temp, args.cc)
        files = []
        for role in ("BooterLoadUcode", "BooterUnloadUcode"):
            source = ogkm / f"src/nvidia/generated/g_bindata_kgspGetBinArchive{role}_AD102.c"
            parts = decode(source, {"BINDATA_LABEL_" + label for label in ("IMAGE_PROD", "SIG_PROD", "PATCH_LOC", "PATCH_SIG", "PATCH_META", "NUM_SIGS", "HEADER_PROD")})
            path = temp / role
            data = booter_wrapper(parts)
            path.write_bytes(data)
            files.append(str(path))
            sources.append(source)
            external.append({"role": role, "family": "AD102", "wrapper_bytes": len(data), "wrapper_sha256": digest(path), "image_bytes": len(parts["BINDATA_LABEL_IMAGE_PROD"]), "production_signature_bytes": len(parts["BINDATA_LABEL_SIG_PROD"])})
        source = ogkm / "src/nvidia/generated/g_bindata_kgspGetBinArchiveGspRmBoot_AD102.c"
        parts = decode(source, {"BINDATA_LABEL_UCODE_IMAGE_PROD", "BINDATA_LABEL_UCODE_DESC_PROD"})
        sources.append(source)
        for label in ("BINDATA_LABEL_UCODE_IMAGE_PROD", "BINDATA_LABEL_UCODE_DESC_PROD"):
            path = temp / label
            path.write_bytes(parts[label])
            files.append(str(path))
            external.append({"role": label, "family": "AD102", "bytes": len(parts[label]), "sha256": digest(path)})
        source = ogkm / "src/nvidia/generated/g_bindata_ksec2GetBinArchiveSecurescrubUcode_AD10X.c"
        parts = decode(source, {"BINDATA_LABEL_" + label for label in ("IMAGE_PROD", "SIG_PROD", "PATCH_LOC", "PATCH_SIG", "PATCH_META", "NUM_SIGS", "HEADER_PROD")})
        path = temp / "Scrubber"
        data = booter_wrapper(parts)
        path.write_bytes(data)
        files.append(str(path))
        sources.append(source)
        external.append({"role": "SecurescrubUcode", "family": "AD10X", "wrapper_bytes": len(data),
                         "wrapper_sha256": digest(path), "image_bytes": len(parts["BINDATA_LABEL_IMAGE_PROD"]),
                         "production_signature_bytes": len(parts["BINDATA_LABEL_SIG_PROD"])})
        deps = []
        for alias, name, path in [("linux_ref", "nv-rs-core", linux / "src/nvidia"), ("windows_port", "nv-win-core", ROOT / "src/nvidia")]:
            deps.append(f'{alias}={{package="{name}",path={json.dumps(str(path))}}}')
        (temp / "Cargo.toml").write_text('[package]\nname="boot-artifacts-parity"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n' + '\n'.join(deps) + '\n')
        (temp / "src").mkdir()
        shutil.copyfile(ROOT / "tools/boot_artifacts_linux_parity.rs", temp / "src/main.rs")
        shutil.copyfile(ROOT / "src/nvidia/tests/support/boot_artifacts.rs", temp / "src/fixture.rs")
        result = subprocess.run(["cargo", "run", "--offline", "--quiet", "--", *files], cwd=temp, env=settings, capture_output=True, text=True)
        if result.returncode:
            raise SystemExit(result.stdout + result.stderr)
        report = json.loads(result.stdout)
    fuse_header = ogkm / "src/common/inc/swref/published/ampere/ga100/dev_fuse.h"
    for ucode, register in [(3, 0x824148), (13, 0x824170)]:
        macro = f"NV_FUSE_OPT_FPF_SEC2_UCODE{ucode}_VERSION"
        match = re.search(r"^#define\s+" + macro + r"\s+(0x[0-9a-fA-F]+)", fuse_header.read_text(), re.M)
        if not match or int(match[1], 16) != register:
            raise ValueError("Unexpected public register for " + macro)
    report["sec2_register_header_sha256"] = digest(fuse_header)
    report["sec2_microcode_ids"] = {"BooterLoad": 3, "BooterUnload": 3, "Scrubber": 13}
    report.update(layout)
    report["external_artifact_metadata"] = external
    report["external_generated_source_sha256"] = {str(path.relative_to(ogkm)): digest(path) for path in sources}
    report["linux_head"] = subprocess.check_output(["git", "-C", str(linux), "rev-parse", "HEAD"], text=True).strip()
    report["linux_source_sha256"] = digest(linux / "src/nvidia/src/gpu/ga10x_gsp.rs")
    report["source_sha256"] = {name: digest(ROOT / name) for name in ("src/nvidia/src/gpu.rs", "src/nvidia/src/gpu/boot_artifacts.rs", "src/nvidia/src/gpu/fwsec.rs", "src/nvidia/src/gpu/falcon_hs.rs", "src/nvidia/src/gpu/falcon_dma.rs", "src/nvidia/tests/boot_artifact_preparation.rs", "src/nvidia/tests/support/boot_artifacts.rs", "tools/boot_artifacts_linux_parity.rs", "tools/check_boot_artifacts.py")}
    report["firmware_execution"] = "unrun; formats/prepared bytes only"
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
