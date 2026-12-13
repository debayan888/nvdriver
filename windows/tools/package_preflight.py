#!/usr/bin/env python3
"""Package the management-only Windows inventory tool, without kernel binaries."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parents[1]
README = """RTX 4050 Laptop preflight v0.1

This is a management-metadata collector, not a replacement graphics driver.
It does not install/load a kernel driver, change boot/security settings, tune
clocks, or execute GPU firmware. Keep your working NVIDIA/OEM driver installed.
No Administrator session is required by the script; unavailable optional
queries are recorded in the report's errors array.

1. Extract this archive into a new directory on the Windows laptop.
2. Open PowerShell in that directory and run:
   powershell -NoProfile -File .\\tools\\capture_laptop_inventory.ps1
3. The script prints the output directory containing laptop-inventory.json
   and checksum.json. Retain both files for the next implementation stage.
   Inspect the JSON before sharing: it includes OEM model, hardware IDs,
   installed display-driver versions and OS/security metadata.

If Windows script policy blocks execution, stop and report the message; this
bundle does not change policy automatically. No experimental driver installation
should be attempted from this package: there are no .sys/.inf/.cat files in it.

Verification: manifest.json records SHA-256 for every included content file.
The portable test uses mocked management queries; it is not a Windows/GPU
validation claim. Windows GPU initialization remains unimplemented/unverified.
"""


def package(output: Path) -> dict:
    files = {
        "README.txt": README.encode(),
        "tools/capture_laptop_inventory.ps1": (ROOT / "tools/capture_laptop_inventory.ps1").read_bytes(),
        "tests/laptop-inventory/test_inventory.ps1": (ROOT / "tests/laptop-inventory/test_inventory.ps1").read_bytes(),
    }
    manifest = {
        "version": "0.1",
        "scope": "management metadata only",
        "kernel_driver_included": False,
        "windows_gpu_validation": "unrun",
        "files": [{"path": name, "sha256": hashlib.sha256(content).hexdigest()} for name, content in files.items()],
    }
    files["manifest.json"] = (json.dumps(manifest, indent=2) + "\n").encode()
    output.parent.mkdir(parents=True, exist_ok=True)
    # Exclusive creation preserves an earlier bundle until explicitly removed.
    with zipfile.ZipFile(output, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, content in files.items():
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, content)
    # Verify delivered bytes, file membership and absence of kernel packages.
    with zipfile.ZipFile(output) as archive:
        assert set(archive.namelist()) == set(files)
        for item in manifest["files"]:
            assert hashlib.sha256(archive.read(item["path"])).hexdigest() == item["sha256"]
        assert not any(Path(name).suffix.lower() in {".sys", ".inf", ".cat", ".exe"} for name in archive.namelist())
    return {"path": str(output), "sha256": hashlib.sha256(output.read_bytes()).hexdigest(), "scope": manifest["scope"]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/rtx4050-preflight-v0.1.zip")
    args = parser.parse_args()
    print(json.dumps(package(args.output), indent=2))
