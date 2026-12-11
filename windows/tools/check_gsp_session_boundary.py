#!/usr/bin/env python3
"""Exercise the actual kernel GSP session and DMA wrapper with host-only boundaries."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, default=ROOT / "target/gsp-session-boundary/result.json")
    args = parser.parse_args()
    nt = (ROOT / "kernel-wddm/src/nt.rs").read_text()
    constants = []
    for name in ("MM_CACHED", "MM_NON_CACHED", "MM_WRITE_COMBINED", "NVWIN_POOL_TAG", "POOL_FLAG_NON_PAGED"):
        match = re.search(r'pub const ' + name + r'\b.*?;', nt, re.S)
        if match is None:
            raise SystemExit(f"NT constant missing: {name}")
        constants.append(match[0])
    with tempfile.TemporaryDirectory(prefix="nvwin-session-boundary-") as directory:
        temp = Path(directory)
        (temp / "src").mkdir()
        (temp / "Cargo.toml").write_text(
            '[package]\nname="nvwin-session-boundary"\nversion="0.0.0"\nedition="2024"\n'
            '[dependencies]\n'
            f'nv-win-core={{path={json.dumps(str(ROOT / "src/nvidia"), ensure_ascii=False)}}}\n'
            f'nv-win-abi={{path={json.dumps(str(ROOT / "src/common/abi"), ensure_ascii=False)}}}\n'
        )
        (temp / "src/nt_constants.rs").write_text("\n".join(constants))
        shutil.copyfile(ROOT / "src/nvidia/tests/support/gsp_elf.rs", temp / "src/fixture.rs")
        modules = '\n'.join(f'#[path={json.dumps(str(ROOT / "kernel-wddm/src" / (name + ".rs")), ensure_ascii=False)}] mod {name};'
                            for name in ("dma", "gsp_session"))
        harness = (ROOT / "tools/gsp_session_boundary_tests.rs").read_text()
        (temp / "src/lib.rs").write_text(modules + '\n' + harness)
        subprocess.run(["cargo", "+1.100.1", "test", "--offline", "--manifest-path", str(temp / "Cargo.toml"),
                        "--lib", "--", "--test-threads=1"], cwd=ROOT, check=True)
        source = (ROOT / "kernel-wddm/src/gsp_session.rs").read_text()
        probe = "self.cc_state.probe_hw(bar0)?;"
        if source.count(probe) != 1:
            raise SystemExit("MMIO regression mutation no longer identifies the status check")
        (temp / "src/gsp_session_regression.rs").write_text(source.replace(probe, "let _ = self.cc_state.probe_hw(bar0);", 1))
        (temp / "src/lib.rs").write_text(
            f'#[path={json.dumps(str(ROOT / "kernel-wddm/src/dma.rs"), ensure_ascii=False)}] mod dma;\n'
            '#[path="gsp_session_regression.rs"] mod gsp_session;\n' + harness
        )
        regression_test = "tests::mmio_probe_failure_is_propagated_before_firmware_or_dma_acquisition"
        negative = subprocess.run(
            ["cargo", "+1.100.1", "test", "--offline", "--manifest-path", str(temp / "Cargo.toml"),
             "--lib", regression_test, "--", "--exact", "--test-threads=1"], cwd=ROOT, text=True, capture_output=True,
        )
        if negative.returncode == 0 or regression_test + " ... FAILED" not in negative.stdout:
            raise SystemExit("MMIO negative test did not detect the intended regression:\n" + negative.stdout + negative.stderr)
        print("PASS: restoring the discarded MMIO error is detected by the actual session test")
    report = {
        "passed": True, "host_session_tests": 5, "dma_allocation_failure_positions": 11,
        "negative_regression_checks": 1,
        "scope": "actual kernel GSP session and DMA wrapper; mocked NT allocation, firmware and MMIO; no Windows/GPU execution or live teardown proof",
        "source_sha256": {name: hashlib.sha256((ROOT / name).read_bytes()).hexdigest() for name in
                          ("kernel-wddm/src/gsp_session.rs", "kernel-wddm/src/dma.rs", "kernel-wddm/src/nt.rs",
                           "src/nvidia/src/gpu/gsp_live.rs", "src/nvidia/src/gpu/ga10x_gsp.rs", "src/nvidia/src/gpu/gsp_transport.rs",
                           "tools/gsp_session_boundary_tests.rs", "src/nvidia/tests/support/gsp_elf.rs")},
    }
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(json.dumps(report, indent=2) + "\n")
    print("PASS: actual session error/cleanup paths, all eleven DMA failure positions; host mocks only")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
