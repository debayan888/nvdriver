#!/usr/bin/env python3
"""Execute the real PCI boundary on host memory with mocked NT mapping calls.

No GPU/device is opened. NT data declarations are extracted unchanged from the
driver source; their Windows layout is checked separately by the WDK oracle.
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


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, default=ROOT / "target/pci-boundary/result.json")
    args = parser.parse_args()
    nt = (ROOT / "kernel-wddm/src/nt.rs").read_text()
    declarations = []
    for name in ("CmPartialResourceDescriptor", "CmPartialResourceList",
                 "CmFullResourceDescriptor", "CmResourceList"):
        match = re.search(r'(#\[repr\([^\n]+\)\]\n(?:#\[[^\n]+\]\n)*pub struct ' + name + r'\s*\{.*?\n\})', nt, re.S)
        if match is None:
            raise SystemExit(f"Driver NT declaration missing: {name}")
        declarations.append(match[1])
    for name in ("CM_RESOURCE_TYPE_MEMORY", "CM_RESOURCE_TYPE_MEMORY_LARGE", "PAGE_NOCACHE", "PAGE_READWRITE"):
        match = re.search(r'pub const ' + name + r'\b.*?;', nt, re.S)
        if match is None:
            raise SystemExit(f"Driver constant missing: {name}")
        declarations.append(match[0])
    with tempfile.TemporaryDirectory(prefix="nvwin-pci-boundary-") as directory:
        temp = Path(directory)
        # Cargo accepts quoted Unix paths as TOML strings on this host.
        manifest = ('[package]\nname="nvwin-pci-boundary"\nversion="0.0.0"\nedition="2024"\n'
                    '[dependencies]\n'
                    f'nv-win-core={{path={json.dumps(str(ROOT / "src/nvidia"))}}}\n'
                    f'nv-win-abi={{path={json.dumps(str(ROOT / "src/common/abi"))}}}\n')
        (temp / "Cargo.toml").write_text(manifest)
        (temp / "src").mkdir()
        (temp / "src/nt_data.rs").write_text("\n".join(declarations))
        code = (f'#[path={json.dumps(str(ROOT / "kernel-wddm/src/pci.rs"))}] mod pci;\n'
                + (ROOT / "tools/pci_boundary_tests.rs").read_text())
        (temp / "src/lib.rs").write_text(code)
        subprocess.run(["cargo", "+1.100.1", "test", "--offline", "--manifest-path", str(temp / "Cargo.toml"),
                        "--lib", "--", "--test-threads=1"], cwd=ROOT, check=True)
        # Reproduce the former missing mapping-alignment guard without executing
        # any unaligned volatile instruction. Only the geometry test is run.
        source = (ROOT / "kernel-wddm/src/pci.rs").read_text()
        guard = " || bar.physical_address & 3 != 0"
        if source.count(guard) != 1:
            raise SystemExit("Alignment regression mutation no longer identifies the guard")
        (temp / "src/pci_regression.rs").write_text(source.replace(guard, "", 1))
        (temp / "src/lib.rs").write_text(
            '#[path="pci_regression.rs"] mod pci;\n'
            + (ROOT / "tools/pci_boundary_tests.rs").read_text()
        )
        negative = subprocess.run(
            ["cargo", "+1.100.1", "test", "--offline", "--manifest-path", str(temp / "Cargo.toml"),
             "--lib", "tests::mapping_validates_geometry_and_os_failures_and_caps_the_aperture",
             "--", "--exact", "--test-threads=1"], cwd=ROOT, text=True, capture_output=True,
        )
        if negative.returncode == 0 or "tests::mapping_validates_geometry_and_os_failures_and_caps_the_aperture ... FAILED" not in negative.stdout:
            raise SystemExit("Mapping guard negative test did not detect the intended regression:\n"
                             + negative.stdout + negative.stderr)
        print("PASS: restored missing mapping-alignment guard is rejected by the geometry test")
    print("PASS: actual PCI boundary on host RAM and NT mocks only; no GPU or Windows execution")
    report = {
        "passed": True, "host_memory_tests": 3, "negative_regression_checks": 1,
        "scope": "actual Rust PCI boundary on ordinary host RAM; NT mapping mocks; no Windows/GPU execution",
        "pci_source_sha256": hashlib.sha256((ROOT / "kernel-wddm/src/pci.rs").read_bytes()).hexdigest(),
        "nt_source_sha256": hashlib.sha256(nt.encode()).hexdigest(),
        "harness_sha256": hashlib.sha256((ROOT / "tools/pci_boundary_tests.rs").read_bytes()).hexdigest(),
    }
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
