# Changelog

## 0.27 development checkpoint — 2026-12-13

[Windows upstream review](analysis/ada-windows-upstream.md) covers the
v0.2.0 MSI and newer source. Neither supports live RTX 4050 Laptop startup.
Integrated 21-buffer ownership, the command header and device state locking.
[Evidence](reports/ada-v0.27/) includes the static MSI audit and mock tests.

## 0.26 development checkpoint — 2026-12-13

[Queue backing and RMARGS](analysis/ada-queue.md) now support fragmented
page runs. All 384 initial records matched the compiled public reference.
[Evidence](reports/ada-v0.26/) covers 150 workspace tests and the x64 probe.
WDDM ownership and command/status queue linking remain open.

## 0.25 development checkpoint — 2026-12-13

[Ada LibOS layout](analysis/ada-libos.md) adds the eight release logs,
RMARGS descriptor and optional OOM report. The compiled reference matched
all 256 pages. [Offline evidence](reports/ada-v0.25/) covers 146 workspace
tests and the x64 probe. GSP argument contents and live execution remain open.

## 0.24 development checkpoint — 2026-12-13

[Simulated normal boot through FRTS](analysis/ada-normal-prefix.md) now
uses one retained owner for SEC2 and GSP. All 271 injected operation failures
stopped at the fault. [Reports](reports/ada-v0.24/) include the offline
gate and mock logs. Native startup remains disabled.

## 0.23 development checkpoint — 2026-12-13

[FWSEC preparation](analysis/ada-fwsec-owner.md) now checks the adapter
handle, isolates the GSP image in a tenth buffer and rejects overlapping
V3 patch regions. Six offline gates passed. See [evidence](reports/ada-v0.23/).
Native startup remains disabled. Next verify GSP sequencing and error exits.

## 0.22.1 development checkpoint — 2026-12-13

The FRTS completion check validates the firmware error field, initialized
WPR2 and expected start page in order. WPR2 reports 28 page bits, so Ada
planning now rejects ranges beyond that limit. All 30,720 simulated read
traces and decisions matched the compiled public block. No GPU was accessed.

## 0.22 development checkpoint — 2026-12-13

The normal-boot firmware command now borrows a validated 1 MiB FRTS
region from the Ada handoff. Both mock paths compare the encoded command
with serialized WPR metadata. Invalid sizes unwind all nine allocations.
The six offline gates passed with 140 workspace tests. No GPU execution.

## 0.21 development checkpoint — 2026-12-13

The board helper checks an exact expansion ROM length and SHA-256, then
retains the snapshot for FWSEC V3 planning. The 26 firmware tests passed,
including malformed input, read failure and cleanup. Five deliberate
regressions and a lifetime violation were detected. No board is approved.

## 0.20 development checkpoint — 2026-12-13

The firmware owner now selects a unique release from exact RTX 4050 Laptop
PCI and OEM subsystem data. The compiled approval list is empty. Synthetic
tests cover both device IDs and failure at every hash position. All 22
firmware tests and six offline gates passed. No device was accessed.

## 0.19 development checkpoint — 2026-12-13

The five-file owner now checks role-specific SHA-256 digests before register
selection and planning. Synthetic tests detect swapped Booters and changes
to each file. All 17 firmware tests and six offline gates passed. Production
trust, OEM compatibility and GPU execution remain open.

## 0.18.1 development checkpoint — 2026-12-13

Corrected the synthetic scrubber fixture to reflect the distinct public SEC2
microcode ID. The pinned Ada profile now rejects a scrubber used as a Booter
and vice versa before returning signature register addresses or a bundle plan.
The two Booters still need independent identity verification. All 138 workspace
tests and the external production metadata checks passed.


## 0.18 development checkpoint — 2026-12-13

The Ada planner now requires an independently supplied GSP release. It rejects
mismatches, malformed termination and duplicate selected sections. The new
[reference check](analysis/gsp-release.md) matched 2,625 version decisions
and verified three stricter duplicate rejections. All 137 workspace tests,
14 firmware host tests and the six offline gates passed. The Windows-target
probe retains 25 exports. Signed package selection and GPU execution remain open.


## 0.17.1 development checkpoint — 2026-12-13

Windows-host [CI passed for 0.17](https://github.com/debayan888/nvdriver/actions/runs/49114394769).
The follow-up adds explicit ownership of potentially device-visible memory.
A failed submission can return without dropping the nine allocations. The
adapter must retain the owner and establish quiescence independently before
reclamation. Losing the owner would leak memory. Native integration is pending.
See [the lifetime audit](analysis/ada-dma-lifetime.md).


## 0.17 development checkpoint — 2026-12-13

Astra resumed work from the three verified handover files. SEC2 role checks
now cover scrubber completion, Booter mailbox results and WPR2 state on unload.
The direct adapter also rejects mismatched engines and ambiguous masks.
The Linux cross-build passed all six gates and 133 workspace tests.
Of 2,634 public wrapper comparisons, 2,514 matched exactly and 120 confirmed
the stricter unload reset error policy. See [the role audit](analysis/ada-hs-roles.md).
Native Ada startup, actual GPU tests, packaging and recovery remain outstanding.


## 0.16 development checkpoint — 2026-12-11

Adds offline HS launch implementation; it is not a bootable driver release.

- Implemented checked FBIF/coherent-transfer, PKC, BOOTVEC/mailbox and CPU alias
  start/halt ordering in the safe core. Successful staging returns a single-use
  token; transport/clock failures stop immediately with phase/status diagnostics.
- Bound prepared-image launch plans to owner borrows and actual ADLs; reject
  unsupported SEC2 profiles and signatures outside loaded DMEM before GPU I/O.
- Passed ten new core tests, 432 compiled public-helper traces (304 timeouts),
  21 constant checks, two negative regressions, four lifetime compile-fail checks
  and engine/signature failure cleanup tests. Three external production HS
  records pass geometry/profile checks without firmware execution.
- Passed the six-step Linux cross-build gate: 120 workspace tests, both Clippy
  passes and PE hygiene. The retained-method probe covers 21 exports with a
  616-byte maximum detected frame. Total native-boundary host tests: 44.
- [Windows-host CI](https://github.com/debayan888/nvdriver/actions/runs/48730895406) passes the six-step offline gate and seven host-mock suites at `a37e6c68`; no driver was loaded.
- Native startup and its restricted MMIO allowlist remain unchanged. No kernel/
  GPU boot, color, CUDA, thermal, recovery or performance result is claimed.

## 0.15.2 development checkpoint — 2026-12-11

This is offline-verified development source for the Windows companion. It is not
a bootable RTX 40-series driver release. Windows kernel/GPU execution,
display/colors, CUDA, thermal behavior and performance comparisons remain unrun.

- Isolated the kernel Cargo workspace so the Windows companion also builds when
  nested under the existing Linux repository.
- Added an engine-specific native Falcon adapter with checked MMIO, cancellation,
  session time/operation budgets and monotonic integer QPC timing. Its register
  allowlist excludes voltage, power, clock-control and CPU-start registers.
- Corrected AMD64 mapped-register ordering to the WDK read/compiler-barrier and
  write/full-fence contracts. Checked accesses return errors for invalid offsets.
- Added five native host tests, 100,030 exact integer conversions, two negative
  regression checks, selected timer ABI/layout and register-order compiler checks.
- Made the six-step PowerShell offline gate explicitly support Linux cross-builds;
  added kernel Clippy, source-hashed results and audit-before-staging. Windows-host
  compilation remains separate from unrun Windows-kernel execution.
- Windows-host CI passed the offline build and all seven host-mock suites at
  commit `0a65693a`; [run evidence](https://github.com/debayan888/nvdriver/actions/runs/48725827700). No driver/GPU was loaded.
- Added boot acceptance/recovery planning and developer/provenance documentation.

## 0.14 — reset/core selection

Added bounded Ada GSP/SEC2 engine reset and Falcon selection, phase/status errors,
clock/read guards and blocked-BCR rejection. Ten tests include 34 boundary fault
cutpoints. Of 480 public-HAL traces, 440 match exactly and 40 verify the deliberate
stricter timeout return. Eighteen compiled register facts and two negative checks
pass. Native startup remains disconnected.

## 0.13 — Falcon DMA

Retained FWSEC V3 IMEMVirtBase, added checked HS transfer geometry and the public
queue/base/command/idle ordering, and bound plans to owned descriptors/ADLs.
Seven DMA tests and 768 compiled-public-helper traces pass, including 272 timeout
cases; two negative changes are detected. No firmware launch was enabled.

## 0.12.1 and earlier — foundation and Ada preparation

- Identified both RTX 4050 Laptop IDs, corrected startup failure propagation and
  added a read-only Windows management-inventory script.
- Corrected selected WDDM callback slots, arguments, versions, query IDs and
  interrupt envelopes against complete external WDK headers.
- Added checked FWSEC, Booter/RISC-V, streaming payload, WPR and GMCAPI/NVKV
  preparation with source-hashed public/Linux comparisons. These do not prove
  stock Windows parity or hardware execution.
- Added image-directory firmware ownership, exact reads, shared bundle budgets,
  role errors and cleanup/retry; nine independent modern WDDM memory buffers use
  logical ADL addresses rather than CPU physical-address assumptions.
- Added actual-module PCI/DMA/session/firmware/memory/preparation host fault tests
  and retained-method compile-only PE probes. No proprietary binaries, SDK
  headers or firmware blobs are distributed in this companion.

Earlier upstream wave reports contain readiness/performance claims superseded
by the current README, HANDOFF and analysis audits. No measured speedup, unlocked
physical bandwidth, working graphics/CUDA or safe laptop installation is claimed.
