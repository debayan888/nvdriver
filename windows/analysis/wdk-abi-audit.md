# Windows miniport ABI and startup audit

Evidence: **[A][V], Linux-hosted compilation and offline tests only**. No Windows
execution or GPU execution occurred. These corrections supersede conflicting
offset/version claims in the earlier `closed-driver-621` notes and wave reports.

## Reference inputs

Microsoft `Microsoft.Windows.WDK.x64` and `Microsoft.Windows.SDK.cpp`, both NuGet
version **10.0.26100.6584**, provide the unmodified 10.0.26100 headers. The downloaded
packages were checked against the SHA-512 `packageHash` in their canonical NuGet
catalog records before extraction. Headers, libraries and catalog records remain
outside this checkout under `/workspace/nvdriver-reference/`.

The probe includes complete `ntddk.h` and `dispmprt.h` for Windows AMD64 and WDDM
3.2. Clang targets `x86_64-pc-windows-msvc`. A case-insensitive VFS overlay provides
Windows include-name semantics on Linux; it does not edit declarations. The
compiler reports 68 warnings from the external headers (including MSVC pragmas
and case differences); no compiler errors are accepted. No C driver code or SDK
declarations are added to the shipped Rust driver.

Important source hashes:

| Input | SHA-256 |
|---|---|
| WDK `km/dispmprt.h` | `261c8b985fe9b01d11dd74cccd611f27220409d34860f918f42c1a0b0b8c4ee7` |
| SDK `shared/d3dukmdt.h` | `e0091629425515f9e56d21a93addb0d06455fc250a3f31d24596180b30531cb5` |

`tools/check_wdk_callback_layout.py` checks **366 facts** with zero differences:
callback-table offsets, the consumed kernel-interface prefix, public versions,
interrupt notification layout, query identifiers, MMU capabilities, and argument
fields, including 62 NT/IRP/resource facts. For argument layouts it extracts the actual Rust declarations and
compiles their `size_of`, `align_of` and `offset_of` values for the Windows target;
it compares those values with constants compiled from Microsoft's types. Both
compiler outputs are read as data; no generated Windows executable is run.
The JSON report lists each compared fact and hashes the Rust DDI source.

## Corrected callback registration and notifications

The public macro **`0x11007` means WDDM 3.2**, not 3.3. Its
`DRIVER_INITIALIZATION_DATA` is 0x608 bytes. The earlier labels for WDDM 2.7,
3.0 and 3.1 were also corrected to the SDK values.

| Callback | Earlier offset | WDK offset |
|---|---:|---:|
| `DxgkDdiRecommendFunctionalVidPn` | 0x120 | 0x130 |
| `DxgkDdiRecommendMonitorModes` | 0x130 | 0x160 |
| `DxgkDdiSignalMonitoredFence` | 0x430 | 0x480 |
| `DxgkDdiPresentToHwQueue` | 0x3a0 | 0x488 |
| `DxgkCbNotifyInterrupt` | 0x60 | 0x80 |
| `DxgkCbNotifyDpc` | 0x68 | 0x88 |

All 56 declared initialization-table callback offsets are checked. The consumed
`DXGKRNL_INTERFACE` prefix is 0xa0 bytes and preserves the intervening callbacks;
StartDevice checks the incoming Size before copying it. The original Notify
slots referred to entirely different callbacks, so a size assertion on the old
table alone was insufficient evidence.

`DXGKARGCB_NOTIFY_INTERRUPT_DATA` now has the full 80-byte, eight-byte-aligned
envelope, union at byte 8 and flags at byte 72. DMA completion uses interrupt
type 1 and the fence/node/engine union members. Monitored-fence notification uses
type **11**, with node/engine at bytes 8/12. It no longer reports type 10 or
invents a fence value in that union. The callback's pointer is mutable as in WDK.

## Corrected argument layouts and calling convention

The extended probe found problems hidden by earlier self-consistent Rust offset
assertions. Changes include:

- `DXGK_START_INFO` is 28 bytes, with four-byte-aligned GUID/LUID. The extra
  invented Flags member was removed.
- `DXGKARG_ESCAPE` includes its WDDM 2.2 process handle; CREATEDEVICE preserves
  the eight-byte union and subsequent PASID/process handle.
- Legacy SUBMITCOMMAND now includes its leading context handle, aligned physical
  address, private-data fields and real submission fence position. The consumer
  reads the physical-address member rather than interpreting the context handle
  as a DMA address.
- SUBMITCOMMANDVIRTUAL places EngineOrdinal at 0x38 and NodeOrdinal at 0x3c.
- CREATEHWQUEUE places flags before private-data size and uses a 32-bit
  `D3DKMT_HANDLE` for the progress fence.
- SUBMITCOMMANDTOHWQUEUE places its progress fence ID at 0x08, DMA VA at 0x10
  and DMA size at 0x18, and retains the trailing fence mappings.
- SIGNALMONITOREDFENCE preserves its private-data members before the fence
  address/value. Reading its old value offset read unrelated data.
- MAP/UNMAPCPUHOSTAPERTURE use 64-bit page counts and correct page-array locations.
  The current limited offline consumer explicitly rejects counts exceeding u32
  rather than silently truncating them. Its model is not a verified native
  aperture mapping implementation.
- **ControlInterrupt2 takes its eight-byte argument by value**. Both the callback
  registration and handler were corrected; the checker verifies both Rust sites
  and native function-type compatibility. ControlInterrupt3 remains a pointer.

CREATECONTEXT, SETVIDPNSOURCEADDRESS, MPO3, CREATEPROCESS and BUILDPAGINGBUFFER are
explicitly checked as **prefixes**. Their consumed fields are compared, but full
native sizes/tails and complete output semantics are not claimed. Other complete
argument declarations have size/alignment checks as well as member checks. The
probe additionally compares the machine ABI shapes of all **56 registered DDIs**
and the **four typed kernel callbacks** it invokes. Clang's native type tree is
used to compare parameter count, pointer versus aggregate arguments, scalar
width/signedness and return type. Four negative checks prove that reverting the
ControlInterrupt2 pointer mistake, changing BOOLEAN/size return widths or
dropping a submission argument is detected. This does not verify pointer
pointees, union semantics, IRQL, concurrency, buffer ownership or correct hardware
behavior.

## Adapter query dispatch

Actual query IDs include QuerySegment4=11, GpuMmuCaps=13 and
DisplayDriverCapsExtension=16. Earlier handlers used 24/31/25, which designate
different WDK queries. Other invented aliases for node metadata and version/caps
queries were removed. Native dispatch now returns `STATUS_NOT_SUPPORTED` for
these requests until real providers exist, rather than writing prototype data
into unrelated output structures. Offline model helpers remain clearly labeled.

`DXGK_GPUMMUCAPS` is **24 bytes**, consisting of flags, update mode, virtual
address bit count, 64K leaf-table size, level count and legacy behaviors. The
invented segment IDs/page-size mask were removed. The offline capability model
uses this corrected layout but is not wired into the miniport.

## Startup failure contract

StartDevice previously discarded the live GSP initialization error and returned
success. It now propagates failure, leaves advertised source/child counts at zero
and unmaps BAR0 on failure. Missing required callbacks/session resources fail
explicitly; duplicate starts are rejected before acquiring another mapping.

`GpuAdapter::start_with_backend` snapshots and restores software adapter state
when probing/backend startup fails. Tests cover five backend errors from Added
and Stopped, retry, and rejection without backend execution. This is software
state rollback; backend hardware/DMA cleanup remains a separate obligation.

The unsupported-architecture check in `try_start_live` now occurs before the CC
probe, firmware reads and DMA allocations. Ada/RTX 4050 still deliberately returns
NOT_SUPPORTED: its signed FWSEC/booter/GSP sequence is not implemented. No early
success or synthetic local RM state is treated as firmware readiness.

## Build and validation evidence

Current local results: 92 Rust tests (44 unit, 48 integration), workspace Clippy
with warnings denied, workspace/kernel formatting, seven PE-gate negative/self
tests, and the mocked inventory test pass. The actual kernel crate builds for
Windows AMD64 against the official WDK `ntoskrnl.lib`/`hal.lib`. The build manifest
records those library hashes. PE audit: 74,752 bytes, native subsystem, 30 kernel
imports, maximum detected stack frame 920 bytes, zero forbidden SIMD instructions.

Three additional tests execute the actual PCI boundary against host RAM and NT
mocks, with one negative alignment regression check; see
[the boundary report](pci-boundary.md). The current unsigned image SHA-256 is
`d95e406b464e2de43b81679373616b5ce6c925b39a50bb3f5839193b48e1bd23`.
The current image also contains the DMA lifetime/ELF-table fixes described in
[the payload/DMA report](gsp-payload-and-dma.md), including three additional
DMA host-boundary tests. The new serializer remains outside native startup.
Native pre-launch failure handling additionally passes five actual-session tests
and a negative MMIO regression check; see [the session report](gsp-session-boundary.md).
Firmware loading now uses the documented image-directory handle and rejects
incomplete reads; eight additional tests and three binding facts are covered in
[the loader audit](firmware-loading.md).
Evidence is retained in `target/wdk-validation/`; it is development evidence,
not a Windows load/signing or performance result.

Reproduction (activate the installed compiler/Rust tools first):

```sh
python3 tools/check_wdk_callback_layout.py \
  --wdk-include /workspace/nvdriver-reference/wdk-package/c/Include/10.0.26100.0 \
  --sdk-include /workspace/nvdriver-reference/sdk-package/c/Include/10.0.26100.0
WDK_KM_LIB_DIR=/workspace/nvdriver-reference/wdk-package/c/Lib/10.0.26100.0/km/x64 \
  python3 tools/build_sys.py
```

Remaining work includes the Ada firmware path, current GMCAPI initialization,
native DriverCaps/segment/MMU providers, real allocation/paging/submission and
interrupt completion, WDK mapping/teardown/concurrency review, complete VidPn and
hybrid-laptop power/display support, and UMD compatibility. Several existing
handlers still operate on offline models or return success without doing the
complete requested operation. The selected ABI audit does not make them usable.
Native WDK validation, signing and isolated Windows/GPU validation remain unrun.
