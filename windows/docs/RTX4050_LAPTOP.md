# RTX 4050 Laptop: implementation and release status

The target is Windows 11 x64 on NVIDIA GeForce RTX 4050 Laptop hardware.
Device admission and an unsigned cross-build are implemented. **This is not a
working RTX 4050 graphics or CUDA release. Do not replace a working laptop driver
with this development image.**

## Verified device identities

NVIDIA lists both `10DE:28A1` and `10DE:28E1` as RTX 4050 Laptop GPUs:
[NVIDIA supported GPU table, commit f6913565](https://github.com/NVIDIA/open-gpu-kernel-modules/blob/f6913565e860631c94879f463d0f3e0a7e7da9e2/README.md).
The Windows admission table routes both through the existing Ada/GSP selection.
The INF includes both IDs with an experimental description. OEM subsystem IDs,
VBIOS, laptop power policy and MUX/panel wiring still require target evidence.
These entries establish identification, not functioning hardware support.

## Changes and local evidence

- Admission tests exercise VGA and 3D-controller PCI classes and reject other
  classes/vendors. Integration tests probe synthetic Ada MMIO, select
  `gsp_ga10x.bin`, preserve the PCI ID, stop/restart/remove, and reject an unknown
  device without committing adapter state. No GPU registers are written.
- `tools/build_sys.py` builds the separate `kernel-wddm` crate for
  `x86_64-pc-windows-msvc` using Rust's linker and official WDK libraries when
  `WDK_KM_LIB_DIR` is supplied (otherwise the repository import definitions).
  It records library hashes and runs the PE hygiene gate before staging the unsigned `.sys`,
  audit JSON and SHA-256 manifest. This does not substitute for the native WDK
  validation, signing or Windows execution.
- `tools/capture_laptop_inventory.ps1` records OS/OEM model, both display adapters,
  NVIDIA hardware IDs and optional Device Guard metadata. It preserves query
  failures, refuses an existing output directory, and writes a checksum.
  Portable mocked tests cover those behaviors; real Windows queries remain unrun.

`gpu/fwsec.rs` now provides VBIOS discovery, bounded V2/V3 parsing, existing
signature selection and an offline V3 command-image preparation API. It performs
no MMIO or firmware execution. See [the evidence report](../analysis/fwsec-port.md).

Current-instance validation: 120 Rust tests passed (44 unit tests and 76
integration tests), 7 PE-gate self-tests passed, workspace/kernel formatting and
workspace and separate Windows-target kernel Clippy passed with warnings as errors. The unsigned image is 76,288 bytes; its PE audit reports
30 `ntoskrnl.exe` imports, a largest stack frame of 920 bytes and zero forbidden
SIMD instructions. Its SHA-256 is
recorded in `target/wdk-validation/build-manifest.json`.
The inventory's mocked management-query test passed; Windows execution is unrun.
The firmware port also passed 71,634 synthetic Linux comparisons (with the
explicit V3 virtual-address projection) and 10 compiled
layout checks against the identified NVIDIA public source.
Run evidence is retained in `target/fwsec-validation/` with source hashes.
The preparation code is not yet called by the miniport. Native startup/ABI fixes
changed the image; that does not establish a working Ada firmware path.

The Windows-target compiler check now compares **366 selected WDK facts** against complete
Microsoft WDK/SDK headers with zero differences. It found and corrected callback
slots, command/fence/aperture argument layouts, the ControlInterrupt2 by-value
calling convention, query IDs and the MMU capability layout. Unsupported native
capability providers now fail explicitly instead of returning unrelated prototype
data. See [the WDK audit and its limits](../analysis/wdk-abi-audit.md).
The actual PCI mapping/resource/accessor boundary also passes three host-memory
tests and one negative regression check. Unaligned physical mappings/register
offsets now fail before volatile access. These use ordinary RAM and mocked NT
calls; see [the evidence and limits](../analysis/pci-boundary.md).
The DMA wrapper additionally passes three host-memory tests; post-free slices
and oversized allocation inputs are corrected. A new streaming boot-payload
producer passes 240 Linux scenarios/960 buffer comparisons and 2,166 truncation
comparisons. It is not connected to native startup. See the
[payload/DMA audit and native integration gaps](../analysis/gsp-payload-and-dma.md).
Five further tests exercise the actual kernel session with mocked OS boundaries,
including all eleven allocation failures, early container validation and MMIO
error propagation. Preparation now stops at its first allocation failure. See
[the session report](../analysis/gsp-session-boundary.md); live teardown remains unverified.
Firmware files now use the miniport's documented image-directory handle, and
incomplete reads are rejected. Eight further tests cover file/directory ownership
and lifecycle bodies. Signed-artifact provisioning still needs implementation;
see [the firmware-loading report](../analysis/firmware-loading.md).

Booter and RISC-V image preparation are now implemented separately. Five new
integration tests, 29,312 Booter parser comparisons, 1,296 signature selections,
873 prepared-image comparisons, 50 compiled public-header facts and external
Ada production artifacts passed offline. No vendor bytes are included in the
source bundle. These helpers are not connected to native startup; see
[the Ada artifact audit](../analysis/ada-boot-artifacts.md).

A new immutable WPR handoff plan binds parsed artifact sizes/offsets to explicit
platform properties and independent sysmem addresses. Six tests cover checked
geometry, allocation aliases and failure/retry. Its output matches 384 cases of
the compiled public NVIDIA layout block, with 40 metadata compiler-layout facts
and a complete serialization pattern. It remains outside native startup; see
[the handoff audit and scrubber requirement](../analysis/ada-wpr-handoff.md).
A native CPU owner now acquires five caller-selected Ada artifacts under one
budget, releases failed prefixes, derives signature-register offsets and invokes
the composed parser without executing firmware. Thirteen firmware/lifecycle host
tests and two negative checks pass; the public Ada scrubber also matches Linux.
Provisioning, compatibility and native boot remain incomplete; see
[the artifact-loading audit](../analysis/ada-artifact-loading.md).
The modern WDDM boundary now captures callbacks from the original negotiated OS
interface: ten host tests, three negative checks and 89 selected compiler facts
pass. The nine-buffer Ada CPU preparation owner has five tests,
including 27 acquisition failures with retry, two private allocation failures,
exact byte checks and invalid-geometry rollback. A compile-only PE retaining these
methods passes hygiene with a largest detected frame of 616 bytes. No firmware
execution was connected. Caps, exclusive-access handling and Windows validation
remain required; see [the preparation audit](../analysis/ada-preparation.md).
The Falcon DMA pass now retains V3 FWSEC virtual instruction addresses, uses
queue-space guards before base/command writes, and binds plans to the owner's
prepared descriptors/ADLs. Seven tests, 768 public-helper traces (272 timeouts),
two negative checks and ten FWSEC layout facts pass. The Linux comparison names
its intentional virtual-address correction. No firmware execution was connected;
see [the DMA audit](../analysis/falcon-dma.md).
The subsequent Ada reset path has ten host core tests, 34 I/O/time failure
cutpoints, 18 compiled register facts and 480 public-HAL traces. Forty traces
verify the deliberate stricter core-switch timeout result. Stalled clocks and
blocked BCR reads cannot become successful reset results. The retained-method
probe at that checkpoint covers 16 exports; no native reset or launch was enabled. See
[the reset audit](../analysis/falcon-reset.md).
The restricted native adapter now has five additional host tests, 100,030 exact
integer timing conversions and two negative checks. Actual WDK x64 compilation
confirms selected timer machine signatures and mapped-register ordering. The
six-step PowerShell gate passes in explicit Linux cross-build mode; [Windows-host CI](https://github.com/debayan888/nvdriver/actions/runs/48725827700) passed the build and host mocks at `0a65693a`.
Windows kernel/GPU execution remains separate and unrun. There are 43 standalone host
boundary tests. See [the native I/O audit](../analysis/native-falcon-io.md) and
[boot/recovery requirements](BOOT_AND_RECOVERY.md).
The current source/evidence handoff is `target/rtx4050-development-source-v0.15.2.zip`.

## Reproduce the Linux cross-build

Install the repository's Rust 1.100.1 toolchain with rustfmt/clippy,
`rustup target add x86_64-pc-windows-msvc`, and LLVM tools providing
`llvm-dlltool` and `llvm-objdump`. Then, from the repository root:

```sh
cargo fmt --all -- --check
cargo fmt --manifest-path kernel-wddm/Cargo.toml --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
python3 tests/kernel-module-gate/test_pe_gate_cases.py -v
python3 tools/build_sys.py
pwsh -NoProfile -File tests/laptop-inventory/test_inventory.ps1
```

Outputs: `target/wddm/nvdriver_wddm.sys`, `pe-audit.json`, `build-manifest.json`.
Host tests exclude the kernel crate; the explicit cross-build covers its
compilation and PE properties. The image is unsigned, not catalogued or WHQL
certified, and has never been loaded in Windows in this task.

## Blocking implementation gaps found in source

1. `kernel-wddm/src/gsp_session.rs::try_start_live` only invokes the Blackwell2
   FSP/GSP boot sequence. Other architectures, including Ada, return
   `NOT_SUPPORTED`. The required AD107 VBIOS/FWSEC/booter/scrubber path is not connected.
   Selecting a firmware filename does not implement that path.
2. StartDevice now propagates GSP startup errors, restores software adapter state,
   leaves source/child counts zero and unmaps BAR0 on failure. The architecture
   guard rejects Ada before firmware reads or DMA allocations. Hardware/DMA
   cleanup, concurrency, mapping callbacks and the remaining native DDI semantics
   still need full WDK/reference review and execution evidence. Some handlers
   remain offline models or incomplete success responses.
3. INF copy sections only stage the kernel image. Firmware provisioning and the
   compatibility of stock user-mode graphics/CUDA components remain unresolved.
4. Laptop hybrid graphics, integrated-panel ownership, ACPI power transitions,
   Optimus/MUX routing, sleep/resume, external connectors and OEM thermals have
   no verified RTX 4050 hardware evidence here.
5. Existing parity tooling checks GPU counts and output-file presence; that is
   insufficient evidence of rendering, compute correctness or driver parity.
6. The R620 transport uses a legacy boot handshake that the Linux source audit
   identifies as replaced by GMCAPI initialization. Review against the exact
   firmware branch is required before live integration. GMCAPI framing and NVKV
   codecs are now implemented separately, including 63 native-source golden
   vectors; see [the protocol report](../analysis/gmcapi-wire.md). They are not
   yet connected to the live miniport.

The repository's AGENTS.md requires reference/WDK evidence before changing
firmware sequencing or WDDM handlers. The available Windows notes primarily
describe GB202; no AD107 reference binaries, REA service, Windows VM or physical
RTX 4050 are attached here. Register sequences must not be invented to fill this
gap. The Linux driver cannot be mechanically relinked into a Windows miniport.

The 0.16 safe-core HS sequence now passes ten additional core tests, 432 compiled
public-helper traces (304 timeouts), 21 constant checks and two negative probes.
Native prepared-image leases check SEC2 profiles/loaded-signature placement;
four compile-fail checks enforce normal Rust ownership and single-use staging.
The compile-only retained-method PE now covers 21 exports. No startup call or
native CPU-start permission was enabled. A halt does not prove authentication or
GSP readiness; see [the HS audit](../analysis/falcon-hs.md).

## Next evidence and release gates

The first release target remains RTX 4050 Laptop. Complete live initialization,
correct graphics/compute output, recovery and laptop power management before
performance tuning. Then expose only features established by hardware/firmware
capability discovery, without adding brand-based restrictions. Other GPUs should
reuse verified architecture paths and receive their own validation.

GitHub's unlock list is a development goal, not evidence that every GPU implements
every listed feature. The current Windows tensor-speed-select helper is only
called by its mock test; it is not an active RTX 4050 performance unlock. Likewise,
local RM responses include fixed fan telemetry and unconditional capability bits.
These cannot be accepted as measurements or hardware capability discovery.
Real fuse/engine counts, platform permissions, signed firmware, laptop cooling
and power limits must determine usable capabilities. Cross-GPU claims about
NVLink, MIG, SR-IOV, P2P or V100 HBM tuning do not establish RTX 4050 support.

When ready to collect metadata under the **working stock driver**, run:

```powershell
powershell -NoProfile -File tools\capture_laptop_inventory.ps1
```

A management-only handoff archive is available at
`target/rtx4050-preflight-v0.1.zip`. It contains the collector, its mocked test,
instructions and SHA-256 manifest. It contains no kernel image, driver INF,
catalog or installer and does not replace the working display driver.

This command does not install the experimental image. Record the laptop model,
full hardware IDs, Windows build, stock package version, panel/MUX configuration
and intended graphics/CUDA workloads. Obtain the corresponding authorized
reference artifacts outside the checkout for the AD107 boot and WDDM audit.

After implementation, require native `tools\validate_all.ps1`, WDK INF/catalog
validation and signing, then isolated Windows bring-up with a debugger and
independent display/recovery path. Gates include real firmware-ready evidence,
correct allocation/DMA/interrupt teardown, Direct3D rendering/presentation and
output correctness, CUDA copies/kernel outputs if requested, TDR recovery,
sleep/resume, external outputs, HVCI/Driver Verifier and sustained stock-clock
thermal checks. A production release additionally needs Microsoft's applicable
signing/certification process. None of those Windows/hardware gates passed here.
