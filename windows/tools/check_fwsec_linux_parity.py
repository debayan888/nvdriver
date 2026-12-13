#!/usr/bin/env python3
"""Run the synthetic FWSEC differential corpus against a local Linux checkout."""
from __future__ import annotations

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--linux-root", type=Path, required=True)
    args = parser.parse_args()
    linux = args.linux_root.resolve()
    if not (linux / "src/nvidia/Cargo.toml").is_file():
        raise SystemExit("--linux-root must be an nvdriver checkout containing nv-rs-core")
    settings = os.environ.copy()
    settings["RUSTUP_TOOLCHAIN"] = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    settings["CARGO_TARGET_DIR"] = str(ROOT / "target" / "fwsec-linux-parity")
    # This is a host executable; Windows kernel-link flags cannot apply to it.
    settings.pop("RUSTFLAGS", None)
    settings.pop("CARGO_ENCODED_RUSTFLAGS", None)
    with tempfile.TemporaryDirectory(prefix="nvwin-fwsec-parity-") as directory:
        temp = Path(directory)
        manifest = (
            '[package]\nname = "fwsec-linux-parity"\nversion = "0.0.0"\nedition = "2024"\n'
            '[dependencies]\nlinux_ref = { package = "nv-rs-core", path = '
            + json.dumps(str(linux / "src/nvidia")) + ' }\n'
            + 'windows_port = { package = "nv-win-core", path = '
            + json.dumps(str(ROOT / "src/nvidia")) + ' }\n'
        )
        (temp / "Cargo.toml").write_text(manifest)
        (temp / "src").mkdir()
        (temp / "src/main.rs").write_text((ROOT / "tools/fwsec_linux_parity.rs").read_text())
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=temp, env=settings, check=True)
        result = subprocess.run(["cargo", "run", "--locked", "--offline", "--quiet"], cwd=temp, env=settings, check=True, text=True, capture_output=True)
        report = json.loads(result.stdout)
        report["linux_head"] = subprocess.check_output(["git", "-C", str(linux), "rev-parse", "HEAD"], text=True).strip()
        report["linux_source_sha256"] = hashlib.sha256((linux / "src/nvidia/src/gpu/ga10x_gsp.rs").read_bytes()).hexdigest()
        report["port_source_sha256"] = hashlib.sha256((ROOT / "src/nvidia/src/gpu/fwsec.rs").read_bytes()).hexdigest()
        print(json.dumps(report, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
