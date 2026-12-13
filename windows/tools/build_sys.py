#!/usr/bin/env python3
"""Cross-build and audit an unsigned x64 Windows driver on a Linux host.

Requires the pinned Rust toolchain, its x86_64-pc-windows-msvc target,
llvm-dlltool and llvm-objdump on PATH. Does not install or sign a driver.
PowerShell offline gate: tools/validate_all.ps1 -CrossCompile on Linux.
The default gate mode remains a Windows-host build; neither runs a driver.
"""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-pc-windows-msvc"


def main() -> int:
    if sys.platform != "linux":
        raise SystemExit("Use tools/build_sys.ps1 on Windows; this cross-build is for Linux.")
    for tool in ("cargo", "rustc", "llvm-dlltool", "llvm-objdump"):
        if shutil.which(tool) is None:
            raise SystemExit(f"Missing required tool on PATH: {tool}")
    sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], cwd=ROOT, text=True).strip())
    host_info = subprocess.check_output(["rustc", "-vV"], cwd=ROOT, text=True)
    host = next(line.removeprefix("host: ") for line in host_info.splitlines() if line.startswith("host: "))
    linker = sysroot / "lib" / "rustlib" / host / "bin" / "rust-lld"
    if not linker.is_file():
        raise SystemExit(f"Rust toolchain linker not found: {linker}")

    build_env = os.environ.copy()
    library_dir = build_env.get("WDK_KM_LIB_DIR")
    if library_dir:
        for name in ("ntoskrnl.lib", "hal.lib"):
            if not (Path(library_dir) / name).is_file():
                raise SystemExit(f"Explicit WDK_KM_LIB_DIR lacks {name}: {library_dir}")
    # The Windows target retains its required baseline SSE2/unwind ABI. Forbid
    # extended AVX/FMA exactly as the native build does; audit the resulting PE.
    build_env["RUSTFLAGS"] = (
        f"-C linker={linker} -C target-feature=-avx,-avx2,-fma -C link-arg=/DEBUG:NONE"
    )
    # Encoded flags would take precedence over the explicit flags above.
    build_env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    # Keep artifact location independent of inherited target-dir configuration.
    build_env["CARGO_TARGET_DIR"] = str(ROOT / "kernel-wddm" / "target")
    subprocess.run(
        ["cargo", "build", "--locked", "--release", "--manifest-path",
         str(ROOT / "kernel-wddm" / "Cargo.toml"), "--target", TARGET],
        cwd=ROOT, env=build_env, check=True,
    )
    built = ROOT / "kernel-wddm" / "target" / TARGET / "release" / "nvdriver_wddm.dll"
    audit_process = subprocess.run(
        [sys.executable, str(ROOT / "tools" / "check_kernel_module.py"), str(built)],
        cwd=ROOT, text=True, capture_output=True,
    )
    if audit_process.returncode:
        print(audit_process.stdout, end="")
        print(audit_process.stderr, end="", file=sys.stderr)
        return audit_process.returncode
    audit = audit_process.stdout
    audit_result = json.loads(audit)
    if audit_result.get("passed") is not True:
        raise SystemExit("PE hygiene audit did not pass; no .sys staged.")
    out = ROOT / "target" / "wddm"
    out.mkdir(parents=True, exist_ok=True)
    driver = out / "nvdriver_wddm.sys"
    shutil.copyfile(built, driver)
    audit_result["path"] = str(driver.relative_to(ROOT))
    (out / "pe-audit.json").write_text(json.dumps(audit_result, indent=2) + "\n")
    manifest = {
        "artifact": driver.name,
        "sha256": hashlib.sha256(driver.read_bytes()).hexdigest(),
        "target": TARGET,
        "rustc": host_info,
        "signed": False,
        "validation": "Linux cross-build and PE hygiene only; Windows execution untested",
        "rtx4050_live_gsp": "not implemented",
    }
    library_hashes = {}
    if library_dir:
        for name in ("ntoskrnl.lib", "hal.lib"):
            library = Path(library_dir) / name
            if library.is_file():
                library_hashes[name] = hashlib.sha256(library.read_bytes()).hexdigest()
    manifest["kernel_import_libraries"] = {
        "source": "WDK_KM_LIB_DIR" if library_hashes else "repository definitions",
        "sha256": library_hashes,
    }
    (out / "build-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(audit)
    print(f"Staged UNSIGNED development artifact: {driver}")
    print("RTX 4050 Laptop live GSP boot is not implemented; this is not a working GPU release.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
