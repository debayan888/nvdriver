# Ada WPR handoff preparation

`gpu/ada_wpr.rs` binds parsed GSP/RISC-V artifacts, explicit platform layout
inputs and independent sysmem allocation addresses into an immutable normal-boot
handoff plan. It prepares bytes only. Native Ada startup still returns
`NOT_SUPPORTED`; no firmware or register sequence was executed or enabled.

## Algorithm and source boundary

The top-down layout follows the MIT Linux `gsp_boot::init_wpr_meta_tu102` at
[`5879d3b33b13a10df22b403927027ca7c19111af`](https://github.com/debayan888/nvdriver/blob/5879d3b33b13a10df22b403927027ca7c19111af/src/nvidia/src/gpu/gsp_boot.rs).
It is checked independently against NVIDIA's published
[`kgspPopulateWprMeta_TU102`](https://github.com/NVIDIA/open-gpu-kernel-modules/blob/f6913565e860631c94879f463d0f3e0a7e7da9e2/src/nvidia/src/kernel/gpu/gsp/arch/turing/kernel_gsp_tu102.c)
and `gsp/gsp_fw_wpr_meta.h` at commit
`f6913565e860631c94879f463d0f3e0a7e7da9e2` (620.85.02). References remain
outside the Windows checkout.

The earlier Linux `FbLayout::place_wpr2` convenience helper is not substituted
for full platform discovery: the native source also considers MMU-locked memory,
recovery margins, resolved heap policy and scrubber support. The new constructor
requires those resolved sizes/properties explicitly. It performs no register
decoding, heap-policy calculation or OEM/platform inference. Synthetic 6 GiB
inputs do not establish the user's usable VRAM or a correct laptop reservation.

VGA handling preserves the reference's default final 1 MiB and legacy-workspace
relocation to the final 128 KiB. The optional MMU cap is applied before the
recovery margin and 128 KiB WPR-end alignment. Below FRTS, boot/image placement
uses 4 KiB/64 KiB alignment; non-WPR and WPR heaps use 1 MiB rounding and the
1 MiB metadata guard. Every subtraction/round-up is checked before a plan is
returned. Additional preconditions require MiB-aligned FB and a nonzero requested
WPR heap; Linux's lower-level helper accepts some inputs outside this contract.

## Bound artifact sizes and addresses

`AdaWprPlan` borrows the existing `PayloadPlan` and `RiscvBootImage`; callers
cannot independently provide conflicting boot/image/signature lengths or monitor
offsets. The handoff uses the actual image lengths and **padded signature
allocation size**, matching native `memdescGetSize`, rather than the unpadded
ELF signature section. Paging configuration, boost flag and VF partition count
are explicit resolved inputs, not discovered capabilities or enabled features.

Five sysmem allocations are checked for alignment, arithmetic overflow and
pairwise overlap, including their allocation padding: metadata page, Radix3
tables, bootloader, signature and 4 KiB CrashCat. The metadata allocation is a
separate 4 KiB page, as in native `kgspAllocBootArgs_TU102`.
`normal_boot_argument()` returns that page's supplied GPU-visible address,
matching `_kgspGetBooterLoadArgs` for normal boot only. Resume and GC6 use
different state/arguments and are not supported by this plan.

The plan serializes exactly 256 metadata bytes, writes the padded RISC-V image,
and delegates payload generation using the same page-table address recorded in
metadata. All data-run extents are checked against the five handoff allocations
before any sink call. Existing payload bounds/alignment checks still apply.
Both `verified` and `boot_count` remain zero; software preparation never marks a
firmware authentication successful. Returned metadata is an immutable reference.

The caller still owns all buffers, CPU mappings, data-run disjointness,
IOMMU/device-address validity and CPU/device synchronization. An integer address
is not proof of a usable Windows DMA mapping. Output slices are caller-provided
CPU storage, not implicitly mapped to those addresses. Sink errors can leave
partial output: discard destinations and retry only with valid ownership.

## Verification

Six new integration tests cover a complete handoff, exact geometry and padded
sizes, preserved source/destination tails, MMU cap and recovery-margin ordering,
explicit flags/paging, all five allocation roles, aliases into allocation padding,
overflow/underflow, invalid inputs rejected before sink calls, every sink failure
position and retry, and short destinations without mutation. At this v0.8
checkpoint, **87 tests (44 unit, 43 integration)**, formatting and Clippy passed.

`tools/check_ada_wpr.py` extracts the actual top-down geometry block from the
external public source into a temporary host-only C probe. Register/platform
queries, resolved heap size and post-layout scalar assignments are supplied by
the harness. The probe does not run the whole NVIDIA driver or its policies.
Results:

- **384** complete 256-byte metadata comparisons against the compiled public
  geometry block, across four FB sizes, four VGA cases, MMU caps, recovery
  margins, image sizes and resolved VF counts 0/1/32.
- **256** comparisons against Linux's checked initializer. Its older input API
  lacks `paging_config` and single-VM VF count 1. Paging is explicitly assigned
  before comparison and count-1 cases use only the public C oracle.
- **40** metadata layout facts compare actual Rust compiler size/alignment and
  member offsets with the actual public C type, including all union aliases used
  by the Rust representation. This is separate from the 366 WDK facts and the
  50 Booter/RISC-V public-header facts.
- A serialization pattern populates every Rust/C scalar/array element with a
  distinct value and compares all 256 bytes, covering fields unused by normal
  boot geometry. Its nonzero `verified` pattern tests the codec only, not the
  plan or a firmware authentication result.

```sh
cargo test --locked -p nv-win-core --test ada_wpr_preparation
python3 tools/check_ada_wpr.py \
  --linux-root /workspace/nvdriver \
  --open-gpu-root /workspace/nvdriver-reference/ogkm
```

The source-hashed report is retained in
`target/wdk-validation/ada-wpr-parity.json` and included in the v0.8 source
bundle. No external header, firmware or compiled probe is included.

The v0.8 unsigned Windows AMD64 cross-build passed PE hygiene: 74,752 bytes,
30 kernel imports, largest detected stack frame 920 bytes, zero forbidden SIMD
instructions. Image SHA-256:
`f3a4290f700691a739f6d47ad7903c032345caca780780e5d5c9b5f5459c4ee2`.
The new plan is outside native startup, so that resident-image audit does not
establish stack/IRQL/DMA correctness after future integration.

## Remaining release work

The public 620.85.02 `kgspPrepareScrubberImageIfNeeded_TU102` specifically records
an Ada scrubber workaround (bug 5016200). Native integration must resolve the
actual artifact/release-specific scrubber requirement and execute it correctly;
the plan does not assume all required memory is already scrubbed. The top-down
layout alone cannot validate that hardware precondition.

Signed artifact provisioning/compatibility, verified VBIOS/platform/fuse reads,
FWSEC/SEC2/scrubber execution, WPR programming, version-correct GMCAPI startup and
DMA quiescence remain incomplete. Native graphics/CUDA, hybrid-laptop power and
recovery, Windows WDK validation/signing and isolated GPU testing remain unrun.
This is a source-development checkpoint, not an installable driver release.
The subsequent native artifact owner, current counts and current image digest
are recorded in [the artifact-loading audit](ada-artifact-loading.md).
