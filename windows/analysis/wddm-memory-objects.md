# WDDM 3.x memory object and logical-address boundary

This report describes the v0.10 checkpoint. The v0.12.1 follow-up adds original
native-interface capture and nine-buffer ownership; see
[the preparation audit](ada-preparation.md) for current evidence and limitations.

The v0.10 checkpoint implements `kernel-wddm/src/wddm_memory.rs`: native physical
memory objects, CPU views and address descriptor lists (ADLs). The new component
is not called by device startup. It does not advertise IOMMU support, submit DMA,
program a GPU or execute firmware.

## Why a separate allocator is required

Microsoft's [IOMMU DMA remapping guidance](https://learn.microsoft.com/windows-hardware/drivers/display/iommu-dma-remapping)
states that WDDM 3.x logical addresses need not equal CPU physical addresses.
Drivers supporting logical remapping must use the newer physical-memory-object
callbacks; the older contiguous-memory/MDL callbacks are deprecated in that mode.
The existing `MmAllocateContiguousMemorySpecifyCache`/`MmGetPhysicalAddress`
wrapper alone cannot supply that Windows contract.

Definitions are checked against the complete external Microsoft WDK/SDK
10.0.26100 headers. Callback/argument documentation was read at
MicrosoftDocs/windows-driver-docs-ddi commit
`7515063cea4c9e98db6a92986c5b4ddb0463fd16`. Concept articles were also read from
MicrosoftDocs/windows-driver-docs staging; these are guidance, not observed
Windows execution. No headers were copied into this repository.

## Implemented contract

The owner uses Create/DestroyPhysicalMemoryObject, Map/UnmapPhysicalMemory,
Allocate/FreeAdl and ClosePhysicalMemoryObject callbacks. These functions take
one argument pointer; the adapter is part of the creation arguments, unlike
the older callbacks' extra leading adapter argument. Callback pointers are
provided explicitly from a validated negotiated interface and copied into the
owner. They are not scraped from the miniport's current truncated interface copy.

The constructor supports MDL-backed pages or physically contiguous storage,
with explicit host-physical and device-logical address ceilings and cache policy.
Lengths are page-rounded with checked arithmetic and must fit Rust slice/ADL
page-count bounds. MDLs request `MM_ALLOCATE_FULLY_REQUIRED` (WDK value **4**).
The ADL request uses PreferContiguous for MDLs and RequireContiguous only for
physically contiguous objects, matching the documented flag restriction.

CPU mapping Offset/Size can change on return. The owner checks and retains the
actual base, mapped size and data offset. Initialization clears the owned page
window with scalar volatile stores, preserving mapping prefixes/suffixes.
Unmapping uses the original returned base and actual mapped size. Requested
logical length and rounded backing capacity remain separate; higher-level
firmware metadata must retain its specified logical sizes.

GPU page addresses come only from the ADL, including scattered lists. The owner
checks page counts, recognized flags, alignment, arithmetic and the supplied
device ceiling before publication. `page_runs` preserves ADL order and coalesces
adjacent logical pages. Insufficient output is rejected before modifying it.
There is no CPU-physical-address fallback.

Errors release acquired dependencies in order: ADL, CPU view, physical/adapter
objects. Destroy consumes the paired adapter object once; a malformed success
containing only an adapter object is handled by the documented Close callback,
without calling Destroy with a null physical handle. Explicit close/Drop is
idempotent and clears views, lengths and handles. The type is not Send/Sync.

The unsafe constructor contract requires genuine OS callbacks/returned memory,
a valid adapter, PASSIVE_LEVEL through allocation/access/release, and no GPU
access during construction or destruction. Exposing an address to hardware adds
a caller obligation to establish DMA quiescence before release. Rust ownership,
these tests and a successful callback cannot prove that hardware condition.

## Verification

Six tests execute the actual module with mocked Dxgkrnl callbacks and guarded
host RAM. They cover all three acquisition failures/retry, twelve malformed
responses, missing callbacks/invalid extents, different logical versus physical
addresses, scattered-page coalescing, short output without mutation, all cache
policies, adjusted CPU views, and repeated close/Drop. Guarded prefixes/tails
and callback order are checked. Two negative checks replace the CPU view offset
and ADL-derived addresses in temporary copies; the intended runtime assertions
fail, without treating compile failures or FFI aborts as successful detection.

A Windows-target compiler oracle checks **68 selected facts**, including actual
Rust/C type layouts, union field offsets, flags/constants and seven typed
callbacks. It also rejects the older extra-adapter-argument signature. There
are zero differences. This report is separate from the 366 existing DDI/NT facts;
it does not claim complete interface, ownership or IRQL verification.

A compile-only PE probe retains all memory methods through six verified exports.
It passes the kernel hygiene gate: **5,120 bytes**, no imports, largest detected
frame **328 bytes**, no forbidden floating-point/extended-state instructions.
It is never executed or staged as a driver, and its PE is deleted after audit.
This catches code generation that an unused component's normal link would omit;
it remains a per-function static check, not runtime stack-depth proof.

```sh
python3 tools/check_wddm_memory.py
python3 tools/check_wddm_memory_layout.py \
  --wdk-include /workspace/nvdriver-reference/wdk-package/c/Include/10.0.26100.0 \
  --sdk-include /workspace/nvdriver-reference/sdk-package/c/Include/10.0.26100.0
python3 tools/check_wddm_memory_codegen.py
```

Current evidence includes 92 workspace tests and 30 standalone PCI/DMA/session/
file/modern-memory host tests. Workspace Clippy/formatting and the resident
Windows cross-build pass. The resident image is 74,752 bytes, 30 kernel imports,
largest detected frame 920 bytes, no forbidden instructions; unsigned SHA-256:
`d95e406b464e2de43b81679373616b5ce6c925b39a50bb3f5839193b48e1bd23`.
Source-hashed reports/logs and the compile-only probe audit are retained in
`target/wdk-validation/` and included in the v0.10 source bundle.

## Remaining integration

The new callbacks still need capture from the complete negotiated native
interface and integration into the Ada allocation/preparation owner. Correct
pre-start DriverCapsExt/physical-memory caps, Begin/EndExclusiveAccess silence,
INF compatibility declarations, synchronization, teardown and power transitions
need implementation and Windows validation. The legacy allocator remains in the
unfinished backend; this is not whole-driver IOMMU compatibility or certification.

Ada's platform/VBIOS/fuse acquisition, FWSEC/SEC2/scrubber execution, WPR/GMCAPI
startup, graphics/CUDA, signing and isolated Windows/GPU tests remain incomplete.
No driver was installed and no hardware/performance result is claimed.
