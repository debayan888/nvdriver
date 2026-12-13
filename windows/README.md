# Windows Ada driver companion

Development resumed after the [Astra handover](handover/README.md).
See the [task board](handover/TASK_BOARD.md), [message board](handover/MESSAGE_BOARD.md)
[role audit](analysis/ada-hs-roles.md) and [DMA lifetime audit](analysis/ada-dma-lifetime.md).

Development source for a clean-room Rust Windows 11 x64 NVIDIA driver, focused
first on the **RTX 4050 Laptop**, then other Ada RTX 40-series GPUs.

**There is no bootable/installable candidate yet.** Ada live firmware startup,
working display/colors, CUDA and laptop power/recovery validation remain
incomplete. Do not replace a working NVIDIA/OEM driver with this development
image. No measured speedup or unlocked physical bandwidth is claimed.

Read the [changelog](CHANGELOG.md), [current target status](docs/RTX4050_LAPTOP.md),
[boot/recovery requirements](docs/BOOT_AND_RECOVERY.md) and [handoff](HANDOFF.md).
[Source provenance and licenses](UPSTREAM.md) identify the Windows/Linux/public
NVIDIA bases. Historical upstream wave reports are not current release evidence.

## Target status

| Target | Current evidence | Windows/GPU status |
|---|---|---|
| RTX 4050 Laptop, 10DE:28A1 / 10DE:28E1 | Identification, checked artifact/memory preparation and offline boundaries | Native Ada startup unsupported; device execution unrun |
| Other Ada RTX 40-series GPUs | Shared architecture work; individual boards unvalidated | No stabilized device release |
| Display, CUDA, thermal/power, bandwidth/performance | Acceptance criteria documented | No passing device results or stock comparison |

## Firmware compatibility

The [v0.27 Windows upstream review](analysis/ada-windows-upstream.md) covers
the MSI, device locking, 21 retained buffers and version 2 command header.
The [v0.26 queue layout](analysis/ada-queue.md) prepares 193 shared pages and
the initial RMARGS record. All 384 records matched the compiled public writer.
The [v0.25 LibOS layout](analysis/ada-libos.md) prepares eight logs and
the RMARGS descriptor. All 256 simulated argument pages matched the public writer.
The [v0.24 simulation](analysis/ada-normal-prefix.md) runs the conditional
scrubber and GSP reset through FWSEC completion using mock I/O.
The [v0.23 FWSEC preparation](analysis/ada-fwsec-owner.md) binds the ROM and
firmware plan to the adapter handle and adds a dedicated GSP buffer.
The [v0.22.1 FRTS check](analysis/ada-frts-region.md) ties the firmware command
to the reserved region in the normal-boot memory layout.
The [v0.21 ROM reader](analysis/ada-rom-snapshot.md) checks the board-specific
ROM length and digest before FWSEC V3 planning.
The [v0.20 board selector](analysis/ada-board-policy.md) requires one exact
PCI and OEM match. No hardware record is approved yet.
The [v0.19 firmware owner](analysis/ada-release-pins.md) checks all five files
against independent role digests before planning. The [v0.18.1 release and role checks](analysis/gsp-release.md) require a separate expected
GSP version and reject ambiguous selected ELF sections. Package authentication,
OEM compatibility and native boot integration are still open.

## Implemented foundation

- Safe no_std GPU/ABI crates plus a thin Rust native WDDM boundary; selected
  startup, callback, interrupt, query and argument contracts corrected against WDK.
- Checked FWSEC, Booter/RISC-V, payload/WPR and protocol preparation; firmware
  lookup/budgets/ownership and cleanup with explicit errors and failure tests.
- Modern WDDM memory objects and logical ADL addresses; 21 independent Ada
  buffers, retained HS descriptors and checked transfer geometry.
- Bounded Ada Falcon DMA/reset/core selection, including explicit stricter error
  handling, compiled public-source comparisons and negative regression probes.
- Checked HS staging/start/halt in the safe core, with a single-use staged token,
  prepared-image ownership leases and engine/signature preflight. Native execution
  remains disabled; halt alone does not establish authentication or readiness.
- Restricted native I/O/clock adapter with cancellation and session budgets. Its
  allowlist excludes voltage, power, clock-control and CPU-start registers. It is
  not connected to startup and does not prove hardware presence or safe execution.

See the [HS launch audit](analysis/falcon-hs.md), [native I/O audit](analysis/native-falcon-io.md),
[reset audit](analysis/falcon-reset.md), [DMA audit](analysis/falcon-dma.md) and
[WDK audit](analysis/wdk-abi-audit.md) for evidence and limits.

## Build and validate source

Inside debayan888/nvdriver, first `cd windows`. The Windows companion is an
independent workspace; the existing Linux source is preserved.

Use the pinned Rust toolchain with its Windows MSVC target, Python and LLVM.
Windows builds require the MSVC/WDK development environment. Linux cross-builds
use PowerShell 7 and LLVM. Optional WDK_KM_LIB_DIR selects official external x64
kernel import libraries; otherwise the cross-builder records repository definitions.

```powershell
# Windows-host offline build; does not load a driver.
powershell -NoProfile -ExecutionPolicy Bypass -File tools/validate_all.ps1

# Linux PowerShell 7: explicitly labeled cross-build.
pwsh -NoProfile -File tools/validate_all.ps1 -CrossCompile
```

The gate checks workspace/kernel formatting, workspace and Windows-target kernel
Clippy, workspace tests, unsigned Windows-target build and PE hygiene/self-tests.
It writes source-hashed results and refuses implicit native mode on Linux.
[Developer instructions](docs/DEVELOPMENT.md) list the separate native-boundary
and external-reference checks. Compile-only retained-method probes cover code the
unfinished resident link would omit; none is executed as a driver.

Current Linux-hosted evidence: **150 workspace tests**, **67 native-boundary host
tests**, selected WDK ABI checks, **100,030 timing conversions**, source-reference
traces, six offline gates and retained-method PE checks pass. These are offline
results. Native Windows/kernel/GPU execution, display/color, voltage/power/thermal
behavior and performance comparisons remain unrun. The [Windows-host CI job](https://github.com/debayan888/nvdriver/actions/runs/49146208061) passed the six-step build/offline gate and
seven host-mock suites at commit `c1f94773`. It publishes logs/audit JSON only,
never an installable driver binary. This is not a Windows kernel/GPU boot test.

## First candidate and recovery

A candidate will be announced only with actual isolated Windows/GPU boot results,
checksums, exact hardware/limitations and tested installation/recovery steps.
Windows drivers need SYS/INF/catalog packaging; an EXE wrapper alone is not
functionality. No installer is supplied for the current incomplete implementation.

Keep stock electrical/thermal protections and original driver packages. Boot
failure can require Safe Mode/WinRE; instant rollback and zero damage risk cannot
be guaranteed. See [the acceptance/recovery plan](docs/BOOT_AND_RECOVERY.md).
Physical bus width, lanes, memory channels, fused resources and OEM limits cannot
be promised unlocked. Optimization claims require measured, equivalent workloads.
