#!/usr/bin/env python3
"""Package the current source and offline evidence, excluding driver binaries."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
FORBIDDEN = {".sys", ".dll", ".exe", ".cat", ".lib", ".obj", ".bin", ".fw", ".pfx", ".pvk"}
HANDOFF = """RTX 4050 Laptop development source v0.27

This is source code and Linux-hosted offline validation evidence. It is not an
installable or working RTX 4050 Windows driver. Ada live firmware initialization,
native allocation/paging/display/compute and laptop power support are incomplete.
No .sys, signed catalog, firmware or proprietary SDK/reference headers are included.

Read docs/RTX4050_LAPTOP.md and the audit reports in analysis/, especially
ada-windows-upstream.md, ada-queue.md, ada-libos.md, ada-normal-prefix.md, ada-fwsec-owner.md, ada-frts-region.md, ada-rom-snapshot.md, ada-board-policy.md, ada-release-pins.md, gsp-release.md, ada-hs-roles.md, falcon-hs.md, native-falcon-io.md, falcon-reset.md, falcon-dma.md, ada-preparation.md, wddm-memory-objects.md, ada-artifact-loading.md and ada-wpr-handoff.md. Historical wave reports contain
readiness/ABI claims superseded by these audits.

Safe initial device check while keeping the stock NVIDIA/OEM driver installed:
  powershell -NoProfile -File .\\tools\\capture_laptop_inventory.ps1
This collects management metadata only; it does not load experimental code.
Inspect laptop-inventory.json before sharing it and retain checksum.json.

For source tests, install the pinned Rust toolchain and run:
  cargo test --locked --workspace
This tests the safe core and ABI; the separate kernel crate is excluded.
On a Windows development machine with the documented LLVM/WDK tools, the existing
tools/validate_all.ps1 additionally builds/audits the kernel image. A passing build
does not authorize a GPU install. Native WDK packaging/signing and isolated
debugger-attached Windows/GPU validation remain unrun in this work.

offline-evidence/ holds the current Linux-hosted results, not Windows test logs.
source-manifest.json records the original base commit, local-change status and
SHA-256 of every payload file. This bundle does not publish or commit changes.
"""


def package(output: Path) -> dict:
    names = subprocess.check_output(
        ["git", "ls-files", "--cached", "--others", "--exclude-standard", "-z"], cwd=ROOT
    ).decode().split("\0")
    payload = {}
    for name in sorted(set(filter(None, names))):
        path = ROOT / name
        if path.is_symlink() or not path.is_file() or not path.resolve().is_relative_to(ROOT):
            raise ValueError(f"Not a regular source file: {name}")
        if path.suffix.lower() in FORBIDDEN:
            raise ValueError(f"Binary/reference file cannot enter source bundle: {name}")
        payload[name] = path.read_bytes()
    for name in ("native-layout.json", "rust-tests.log", "clippy.log", "kernel-clippy.log", "cross-build.log", "pe-self-tests.log",
                 "inventory-mock-test.log", "build-manifest.json", "pe-audit.json",
                 "pci-boundary-tests.log", "pci-boundary-result.json",
                 "dma-boundary-tests.log", "dma-boundary-result.json", "gsp-payload-linux-parity.json",
                 "gsp-session-tests.log", "gsp-session-result.json",
                 "firmware-tests.log", "firmware-result.json", "boot-artifacts-parity.json",
                 "fwsec-linux-parity.json", "fwsec-layout.json", "ada-wpr-parity.json",
                 "wddm-memory-tests.log", "wddm-memory-result.json",
                 "wddm-memory-layout.json", "wddm-memory-codegen.json",
                 "ada-preparation-tests.log", "ada-preparation-result.json",
                 "falcon-dma-tests.log", "falcon-dma-reference.json",
                 "gsp-release.json", "ada-queue.json", "ada-libos.json", "ada-role-reference.json", "falcon-hs-tests.log", "falcon-hs-reference.json",
                 "falcon-reset-tests.log", "falcon-reset-reference.json",
                 "falcon-io-tests.log", "falcon-io-result.json", "native-falcon-abi.json",
                 "offline-gate.log", "offline-gate-result.json", "offline-gate-mode-refusal.log"):
        payload[f"offline-evidence/{name}"] = (ROOT / "target/wdk-validation" / name).read_bytes()
    audit = json.loads(payload["offline-evidence/native-layout.json"])
    current_ddi_hash = hashlib.sha256(payload["kernel-wddm/src/dxgk.rs"]).hexdigest()
    if audit.get("passed") is not True or audit.get("rust_ddi_source_sha256") != current_ddi_hash:
        raise ValueError("Native layout evidence is failing or does not match current DDI source")
    nt_hash = hashlib.sha256(payload["kernel-wddm/src/nt.rs"]).hexdigest()
    if audit.get("rust_nt_source_sha256") != nt_hash:
        raise ValueError("NT layout evidence does not match the packaged NT declarations")
    boundary = json.loads(payload["offline-evidence/pci-boundary-result.json"])
    if (boundary.get("passed") is not True or boundary.get("nt_source_sha256") != nt_hash
            or boundary.get("pci_source_sha256") != hashlib.sha256(payload["kernel-wddm/src/pci.rs"]).hexdigest()
            or boundary.get("harness_sha256") != hashlib.sha256(payload["tools/pci_boundary_tests.rs"]).hexdigest()):
        raise ValueError("PCI boundary evidence does not match the packaged source and harness")
    if json.loads(payload["offline-evidence/pe-audit.json"]).get("passed") is not True:
        raise ValueError("PE hygiene evidence did not pass")
    dma = json.loads(payload["offline-evidence/dma-boundary-result.json"])
    if (dma.get("passed") is not True or dma.get("nt_source_sha256") != nt_hash
            or dma.get("dma_source_sha256") != hashlib.sha256(payload["kernel-wddm/src/dma.rs"]).hexdigest()
            or dma.get("harness_sha256") != hashlib.sha256(payload["tools/dma_boundary_tests.rs"]).hexdigest()):
        raise ValueError("DMA evidence does not match the source and harness")
    preparation = json.loads(payload["offline-evidence/gsp-payload-linux-parity.json"])
    if preparation.get("passed") is not True:
        raise ValueError("Boot-payload preparation parity did not pass")
    for name, digest in preparation["windows_source_sha256"].items():
        if hashlib.sha256(payload["src/nvidia/src/gpu/" + name]).hexdigest() != digest:
            raise ValueError(f"Payload preparation evidence is stale: {name}")
    session = json.loads(payload["offline-evidence/gsp-session-result.json"])
    if session.get("passed") is not True:
        raise ValueError("Kernel session boundary tests did not pass")
    for name, digest in session["source_sha256"].items():
        if hashlib.sha256(payload[name]).hexdigest() != digest:
            raise ValueError(f"Kernel session evidence is stale: {name}")
    firmware = json.loads(payload["offline-evidence/firmware-result.json"])
    if firmware.get("passed") is not True:
        raise ValueError("Firmware boundary tests did not pass")
    for name, digest in firmware["source_sha256"].items():
        if hashlib.sha256(payload[name]).hexdigest() != digest:
            raise ValueError(f"Firmware loader evidence is stale: {name}")
    boot = json.loads(payload["offline-evidence/boot-artifacts-parity.json"])
    if boot.get("passed") is not True:
        raise ValueError("Ada boot artifact preparation checks did not pass")
    for name, digest in boot["source_sha256"].items():
        if hashlib.sha256(payload[name]).hexdigest() != digest:
            raise ValueError(f"Ada preparation evidence is stale: {name}")
    wpr = json.loads(payload["offline-evidence/ada-wpr-parity.json"])
    if wpr.get("passed") is not True:
        raise ValueError("Ada WPR handoff checks did not pass")
    for name, digest in wpr["source_sha256"].items():
        if hashlib.sha256(payload[name]).hexdigest() != digest:
            raise ValueError(f"Ada WPR handoff evidence is stale: {name}")
    fwsec = json.loads(payload["offline-evidence/fwsec-linux-parity.json"])
    if (fwsec.get("passed") is not True or fwsec.get("port_source_sha256") !=
            hashlib.sha256(payload["src/nvidia/src/gpu/fwsec.rs"]).hexdigest()):
        raise ValueError("FWSEC parity evidence does not match the packaged source")
    fwsec_layout = json.loads(payload["offline-evidence/fwsec-layout.json"])
    if (fwsec_layout.get("passed") is not True or fwsec_layout.get("port_source_sha256") !=
            hashlib.sha256(payload["src/nvidia/src/gpu/fwsec.rs"]).hexdigest()):
        raise ValueError("FWSEC public-header checks did not pass or are stale")
    for report_name in ("gsp-release.json", "ada-queue.json", "ada-libos.json", "ada-role-reference.json", "falcon-hs-reference.json", "offline-gate-result.json", "falcon-io-result.json", "native-falcon-abi.json", "falcon-reset-reference.json", "falcon-dma-reference.json", "ada-preparation-result.json", "wddm-memory-result.json",
                        "wddm-memory-layout.json", "wddm-memory-codegen.json"):
        memory = json.loads(payload["offline-evidence/" + report_name])
        if memory.get("passed") is not True:
            raise ValueError("WDDM memory check did not pass: " + report_name)
        for name, digest in memory["source_sha256"].items():
            if hashlib.sha256(payload[name]).hexdigest() != digest:
                raise ValueError(f"WDDM memory evidence is stale: {name}")
    payload["SOURCE_HANDOFF.txt"] = HANDOFF.encode()
    base = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    dirty = bool(subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT))
    manifest = {
        "version": "0.27", "scope": "development source and offline evidence",
        "base_commit": base, "local_changes": dirty, "kernel_binary_included": False,
        "windows_gpu_execution": "unrun", "rtx4050_live_firmware": "not implemented",
        "files": [{"path": name, "sha256": hashlib.sha256(data).hexdigest()}
                  for name, data in sorted(payload.items())],
    }
    payload["source-manifest.json"] = (json.dumps(manifest, indent=2) + "\n").encode()
    output.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(output, "x", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, data in sorted(payload.items()):
            info = zipfile.ZipInfo(name, date_time=(2026, 1, 1, 0, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            archive.writestr(info, data)
    with zipfile.ZipFile(output) as archive:
        if set(archive.namelist()) != set(payload):
            raise ValueError("Archive membership differs from source manifest")
        for item in manifest["files"]:
            if hashlib.sha256(archive.read(item["path"])).hexdigest() != item["sha256"]:
                raise ValueError(f"Archive checksum mismatch: {item['path']}")
    return {"path": str(output), "files": len(payload), "bytes": output.stat().st_size,
            "sha256": hashlib.sha256(output.read_bytes()).hexdigest(), "scope": manifest["scope"]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "target/rtx4050-development-source-v0.27.zip")
    print(json.dumps(package(parser.parse_args().output.resolve()), indent=2))
