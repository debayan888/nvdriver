#!/usr/bin/env python3
"""Compare prepared boot bytes with the identified local MIT Linux implementation."""
from __future__ import annotations
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux-root", type=Path, required=True)
    args = parser.parse_args()
    linux = args.linux_root.resolve()
    if not (linux / "src/nvidia/Cargo.toml").is_file():
        raise SystemExit("--linux-root must contain the nv-rs-core source")
    settings = os.environ.copy()
    settings["RUSTUP_TOOLCHAIN"] = "1.100.1"
    settings["CARGO_TARGET_DIR"] = str(ROOT / "target/gsp-payload-linux-parity")
    settings.pop("RUSTFLAGS", None)
    settings.pop("CARGO_ENCODED_RUSTFLAGS", None)
    with tempfile.TemporaryDirectory(prefix="nvwin-payload-parity-") as directory:
        temp = Path(directory)
        dependencies = []
        for alias, name, path in [("linux_ref", "nv-rs-core", linux / "src/nvidia"),
                                  ("linux_abi", "nv-rs-abi", linux / "src/common/abi"),
                                  ("windows_port", "nv-win-core", ROOT / "src/nvidia"),
                                  ("windows_abi", "nv-win-abi", ROOT / "src/common/abi")]:
            dependencies.append(f'{alias}={{package="{name}",path={json.dumps(str(path))}}}')
        (temp / "Cargo.toml").write_text('[package]\nname="gsp-payload-parity"\nversion="0.0.0"\nedition="2024"\n[dependencies]\n'+'\n'.join(dependencies)+'\n')
        (temp / "src").mkdir()
        shutil.copyfile(ROOT / "tools/gsp_payload_linux_parity.rs", temp / "src/main.rs")
        shutil.copyfile(ROOT / "src/nvidia/tests/support/gsp_elf.rs", temp / "src/fixture.rs")
        result = subprocess.run(["cargo", "run", "--offline", "--quiet"], cwd=temp, env=settings,
                                capture_output=True, text=True)
        if result.returncode:
            raise SystemExit(result.stdout + result.stderr)
        report = json.loads(result.stdout)
    report["linux_head"] = subprocess.check_output(["git", "-C", str(linux), "rev-parse", "HEAD"], text=True).strip()
    report["linux_source_sha256"] = {name: hashlib.sha256((linux / "src/nvidia/src/gpu" / name).read_bytes()).hexdigest()
                                     for name in ("gsp_transport.rs", "gsp_boot.rs", "gsp_image.rs")}
    report["windows_source_sha256"] = {name: hashlib.sha256((ROOT / "src/nvidia/src/gpu" / name).read_bytes()).hexdigest()
                                       for name in ("gsp_payload.rs", "gsp_boot.rs", "gsp_image.rs")}
    print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
