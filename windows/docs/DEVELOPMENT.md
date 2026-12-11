# Developing the Windows Ada companion

When checked out inside debayan888/nvdriver, start with `cd windows`. This is an
independent Rust workspace; the parent Linux source/build is preserved. Read
AGENTS.md, HANDOFF.md, CHANGELOG.md and UPSTREAM.md before changing hardware or
native boundaries. Current scope is source/offline verification; RTX 4050 Laptop
is the first target, other Ada RTX 40-series boards remain unvalidated.

Use the pinned toolchain in rust-toolchain.toml with rustfmt/clippy and the
x86_64-pc-windows-msvc target. LLVM must provide llvm-dlltool and llvm-objdump.
On Windows use the documented WDK/MSVC development environment and Python.
On Linux use PowerShell 7, Python 3, LLVM and the Windows Rust target.

```powershell
# Windows-host build + offline gate; never installs the image.
powershell -NoProfile -ExecutionPolicy Bypass -File tools/validate_all.ps1

# Linux PowerShell 7: explicitly identified cross-build, never Windows execution.
pwsh -NoProfile -File tools/validate_all.ps1 -CrossCompile
```

The six steps check workspace/kernel formatting, workspace and Windows-target
kernel Clippy, workspace tests, an unsigned Windows-target image and PE hygiene/
self-tests. Build failures stop the gate. The source-hashed result is in
target/offline-validation/result.json. Neither mode proves a driver loaded or
ran. Default/native mode is refused on Linux rather than silently relabeled.
The [Windows-host CI run](https://github.com/debayan888/nvdriver/actions/runs/48730895406) passed at commit `a37e6c68`;
it builds/tests source without loading a driver. Kernel/GPU execution is unrun.

For official external x64 WDK import libraries set WDK_KM_LIB_DIR to its km/x64
directory. Without it the cross-builder uses repository import definitions.
Record which path was used; no SDK library/header is redistributed. The retained-
method probe currently requires WDK_KM_LIB_DIR and covers code omitted from the
unfinished resident miniport link.

```sh
python3 tools/check_pci_boundary.py
python3 tools/check_dma_boundary.py
python3 tools/check_gsp_session_boundary.py
python3 tools/check_firmware_boundary.py
python3 tools/check_wddm_memory.py
python3 tools/check_ada_preparation.py
python3 tools/check_falcon_io.py
python3 tools/check_wddm_memory_codegen.py
# Requires the pinned external public source; never executes firmware.
python3 tools/check_falcon_hs.py --open-gpu-root /path/to/ogkm
```

These execute actual modules with host RAM/NT mocks or compile-only PE shims;
none accesses a device. External-reference checks additionally require the exact
Microsoft/NVIDIA/Linux/nouveau references described in analysis/. Their paths
are command-line inputs, not files to copy into the repository. No check may be
marked passed when skipped, stale, or blocked. Source bundle packaging rejects
stale source-hashed reports and excludes driver/reference binaries.

The safe HS helper is covered by compiled public-source traces and native image
leases; see [its audit](../analysis/falcon-hs.md). Before native integration,
implement and verify the full lifecycle/time/IRQL, coherent publication,
role-specific authentication, quiescence/recovery, VBIOS/FWSEC, GSP and WDDM paths. Follow
BOOT_AND_RECOVERY.md for actual candidate acceptance. Test-signing/debug setup
belongs in isolated Windows test environments; changes to a laptop's security or
power state require specific user authorization. No live test was run here.

Publish work on a review branch and keep unfinished readiness explicit. Do not
merge without the automated review required by AGENTS.md. Commit messages and PRs
must distinguish offline evidence, native Windows execution, isolated GPU runs
and physical laptop validation. Benchmarks and silicon-unlock claims require
actual results; no such measurements are available for this implementation.
