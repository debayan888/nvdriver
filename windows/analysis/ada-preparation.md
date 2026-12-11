# Ada native callback binding and CPU buffer preparation

The v0.13 follow-up additionally retains HS descriptors and derives checked DMA
plans from actual owned buffers; see [the DMA audit](falcon-dma.md). The numbers
below describe the v0.12.1 checkpoint.

The v0.16 follow-up adds allocation-borrowing HS launch leases and rejects
unsupported SEC2 engine profiles or signatures outside loaded DMEM. Five native
host tests and four lifetime compile-fail checks pass; see [the HS audit](falcon-hs.md).
Native execution remains disabled.

The v0.12.1 checkpoint connects the previously separate WDDM memory boundary and
Ada artifact/handoff serializers. It prepares CPU bytes only. It does not execute
firmware, program GPU registers, establish readiness, expose graphics/CUDA or
claim a working RTX 4050 Laptop release.

## Native interface ownership

`wddm_interface.rs` reads seven modern memory callbacks from the original
negotiated `DXGKRNL_INTERFACE`. The header is 16 bytes. The verified memory slots
start at CreatePhysicalMemoryObject offset 0x1f0 and end at
ClosePhysicalMemoryObject offset 0x228; the required prefix is 0x230 bytes.
OpenPhysicalMemoryObject at 0x220 is skipped. The miniport's older 160-byte cached
prefix does not contain these slots and cannot be used for capture.

Capture validates caller-supplied readable length, advertised Size, supported
3.0/3.1/3.2 version, adapter identity and all seven non-null callbacks. It copies
pointers/identity by value, with no allocation or invocation. Unaligned reads are
supported. Its unsafe contract requires a genuine OS buffer and callable native
pointers; integer address checks cannot establish that condition. StartDevice
uses the original OS buffer and its OS-guaranteed Size, records capture status,
and retains the binding only after successful backend startup. It does not make
an incomplete backend succeed or advertise IOMMU support.

The existing complete WDK/SDK 10.0.26100 compiler oracle now checks **89 selected
facts**, including the actual Rust interface-prefix offsets and seven callback
signatures. The earlier 366 DDI/NT facts and 60 machine callback shapes also pass
again after the startup edit. This proves selected static ABI facts, not runtime
OS availability or lifecycle correctness.

Ten actual-module host tests cover memory ownership and capture, including a
true short allocation, a misleading full Size on a truncated supplied view,
unknown versions/missing callbacks, unaligned input and overwritten source
storage after capture. Three temporary negative changes must fail their intended
runtime assertions: CPU-view offset, ADL address source and supplied-length check.
They are not counted as Windows execution.

## Nine owned buffers

`ada_preparation.rs` allocates independent metadata, page tables, firmware,
RISC-V bootloader, signature, CrashCat report, Booter Load, Booter Unload and
scrubber buffers through the captured modern callbacks. Firmware permits
scattered MDL-backed pages; the other eight request physically contiguous backing
and contiguous ADLs. All published addresses come from ADLs, never a CPU physical
fallback. Host-physical and device-logical ceilings are separate explicit inputs.

An explicit budget covers rounded backing and two private nonpaged allocations
(state/scratch and run storage), before any allocation. The 4 KiB scratch page
and owners live in pool storage rather than a State temporary on the kernel
stack. Options are initialized explicitly in place. Arithmetic, allocation
alignment and disjoint extents across allocations are checked. Genuine Dxgkrnl
allocation/ADL ownership remains an unsafe OS contract; no static serializer can
prove physical ownership or IOMMU mappings.

The owner derives the handoff from actual logical addresses, writes all payload
page tables/data/signature/CrashCat bytes, metadata, padded RISC-V image and three
selected-signature HS images. Source bytes stay borrowed and unchanged. The
normal-boot argument becomes available only after every write succeeds. It is a
metadata address, not proof of authentication or running firmware.

On any failure the partially built owner releases every acquired ADL, CPU view
and memory object, then private state. Explicit close/Drop is idempotent. The
unsafe contract requires PASSIVE_LEVEL, live adapter/callback code and no GPU
access throughout preparation/release. Later DMA publication would add an
obligation to establish GPU quiescence before destruction. This stage is not yet
called from native Ada startup.

## Debugging and evidence

Four host tests execute the actual binding, allocation and preparation modules
with generated artifact records, guarded RAM and multi-object Dxgkrnl/pool mocks.
They verify exact nine-buffer bytes/logical addresses and immutable inputs;
**27 acquisition failures** (Create/Map/AllocateAdl at each of nine positions),
with successful retry in the same mock state after every failure; two private
pool failures; rejection before allocation on an inadequate budget; alias,
invalid framebuffer and exclusive-end overflow rollback. All owners and guards
are checked. These are injected host outcomes, not observed Windows failures.

The method-retaining native PE probe exposed an initial **1,128-byte** frame,
above the repository limit. Splitting allocation, geometry and serialization
into non-inlined stages reduced the largest detected frame to **616 bytes**.
The final compile-only image is 14,336 bytes with 12 verified method-retaining
exports, two ntoskrnl imports and no forbidden instructions. It is deleted after
audit and never executed or staged. These per-function checks do not establish
maximum runtime call depth, IRQL or hardware correctness.

The resident unsigned Windows-target cross-build is 75,264 bytes, 30 NT imports,
largest detected frame 920 bytes, no forbidden instructions. Its SHA-256 is
`85c393928402e5d2795b7204d9964bcb32dca5ffc524af20a140816add987f38`.
It does not retain the unused preparation component; the separate probe covers
that omission. Overall current offline evidence: 92 workspace tests, 38
standalone native-boundary/preparation host tests, workspace and separate Windows-target kernel Clippy (`-D warnings`), formatting,
seven PE-gate self-tests and the management-inventory mock test.

Reproduce with the pinned Rust/LLVM tools and external Microsoft headers/libs:

```sh
python3 tools/check_wddm_memory.py
python3 tools/check_ada_preparation.py
WDK_KM_LIB_DIR=/path/to/wdk/km/x64 python3 tools/check_wddm_memory_codegen.py
```

The additional kernel lint pass caught implicit callback transmute types and
missing safety contracts on existing public unsafe entry points. Callback
conversions now spell out their exact native function types. The existing
entry points document required pointer, IRQL, lifetime and synchronization
obligations; the escape condition was collapsed without changing behavior. Both
workspace and separate Windows-target kernel lint passes now succeed. These
documents state caller obligations; they do not prove callers satisfy them.

Source-hashed reports and logs are in `target/wdk-validation/` and the v0.12.1 source
archive. No SDK headers, firmware or driver binary is included in that archive.

## Remaining release work

The current backend still rejects Ada live initialization. Authentic artifact
provisioning/release matching, OEM VBIOS/platform/fuse acquisition, FWSEC/SEC2,
scrubber ordering/execution, WPR/GSP boot and GMCAPI startup need implementation.
Pre-start capability reporting, exclusive-access silence, synchronization,
legacy allocator replacement, teardown and power transitions are incomplete.
Allocation/paging/scheduling/display and user-mode graphics/CUDA are also
incomplete. Signing, native Windows validation, stock baseline captures and
isolated debugger-attached GPU tests remain unrun. No laptop install, performance
claim or cross-GPU release is justified by this checkpoint.
