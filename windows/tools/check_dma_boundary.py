#!/usr/bin/env python3
"""Execute the actual DMA allocation wrapper against a host allocator and NT mocks.

No Windows kernel, GPU, physical-memory mapping or device file is used.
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
    parser.add_argument("--report", type=Path, default=ROOT / "target/dma-boundary/result.json")
    args = parser.parse_args()
    nt = (ROOT / "kernel-wddm/src/nt.rs").read_text()
    constants = []
    for name in ("MM_CACHED", "MM_NON_CACHED", "MM_WRITE_COMBINED"):
        match = re.search(r'pub const ' + name + r'\b.*?;', nt, re.S)
        if match is None:
            raise SystemExit(f"NT constant missing: {name}")
        constants.append(match[0])
    with tempfile.TemporaryDirectory(prefix="nvwin-dma-boundary-") as directory:
        temp = Path(directory)
        (temp / "src").mkdir()
        (temp / "Cargo.toml").write_text(
            '[package]\nname="nvwin-dma-boundary"\nversion="0.0.0"\nedition="2024"\n'
            '[dependencies]\n'
            f'nv-win-core={{path={json.dumps(str(ROOT / "src/nvidia"))}}}\n'
        )
        (temp / "src/nt_constants.rs").write_text("\n".join(constants))
        harness = (ROOT / "tools/dma_boundary_tests.rs").read_text()
        code = f'#[path={json.dumps(str(ROOT / "kernel-wddm/src/dma.rs"))}] mod dma;\n' + harness
        (temp / "src/lib.rs").write_text(code)
        subprocess.run(["cargo", "+1.100.1", "test", "--offline", "--manifest-path", str(temp / "Cargo.toml"),
                        "--lib", "--", "--test-threads=1"], cwd=ROOT, check=True)
    report = {
        "passed": True, "host_memory_tests": 3,
        "scope": "actual DMA Rust wrapper, host heap and NT mocks; no Windows/GPU execution or DMA quiescence proof",
        "dma_source_sha256": hashlib.sha256((ROOT / "kernel-wddm/src/dma.rs").read_bytes()).hexdigest(),
        "nt_source_sha256": hashlib.sha256(nt.encode()).hexdigest(),
        "harness_sha256": hashlib.sha256(harness.encode()).hexdigest(),
    }
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, indent=2) + "\n")
    print("PASS: DMA wrapper allocation/error/free paths on host RAM; no Windows/GPU execution")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
