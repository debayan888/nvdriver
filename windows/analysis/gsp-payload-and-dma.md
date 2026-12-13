# Boot payload preparation and DMA wrapper checkpoint

Evidence **[A][V]** only. No Windows or physical-GPU execution occurred.

This report records the v0.4 payload/DMA checkpoint. Later native-session
changes, build hashes and failure tests are recorded in
[the startup-session report](gsp-session-boundary.md).

## Implemented payload producer

`gpu/gsp_payload.rs` now prepares the byte buffers that the existing miniport
does not populate correctly. It adapts the MIT Linux `gsp_transport.rs` producer
at commit `5879d3b33b13a10df22b403927027ca7c19111af`, with attribution retained.
Public NVIDIA source at `f6913565e860631c94879f463d0f3e0a7e7da9e2`
corroborates `kgspCreateRadix3_IMPL`, `_kgspCreateSignatureMemdesc` and the
CrashCat size dispatch. External source/headers remain outside the checkout.

The immutable plan borrows ELF64 sections and computes separate page-table,
firmware-data and signature extents. The writer streams three Radix3 levels,
copies firmware into data storage, clears the last-page tail, copies the selected
existing signature with 256-byte padding, and clears a 4 KiB CrashCat destination.
Firmware data can use discontiguous page runs; the table allocation is required
to be contiguous. Platform code must select whether CrashCat applies.

The safe core allocates nothing, performs no MMIO, executes no firmware and
does not alter signed source bytes or fuses. Sink implementations own destination
bounds, CPU/device ordering, IOMMU mappings and memory lifetimes. Firmware
authenticity and exact driver/protocol version matching are separate obligations;
successful serialization does not establish either.

Address alignment, extent overflow, aggregate run length and scratch bounds are
checked before the first destination write. This adds defensive validation to
the Linux producer's valid-input behavior. A sink error propagates unchanged;
already written destinations must be discarded. This is not an atomic DMA commit.

The new truncation tests exposed a gap in `GspElfImage::parse`: it read the used
fields without first requiring the complete section-header table. The parser now
checks the entire table with checked multiplication/addition and requires the
64-byte ELF64 entry size, matching the identified Linux/public-source contract.

## Verification

Five new integration tests cover Ada signature selection, scattered data pages,
byte-for-byte source preservation, signature/data padding, the second leaf-table
boundary at 513 pages, exact-alignment cases, every sink failure position and
retry, invalid address extents rejected before writes, empty sections and every
truncation of a synthetic container.

`tools/check_gsp_payload_linux_parity.py --linux-root /workspace/nvdriver` passes:

- **240 valid scenarios** spanning synthetic Turing/Ada inputs, R580/R620 accepted
  reference versions, image/page/leaf boundaries, five signature sizes and two
  data-run arrangements;
- **960 complete payload-buffer comparisons**, including unused page-table
  entries, tails, signature padding and the CrashCat page;
- **2,166 truncated containers rejected by both implementations**.

The report records source hashes for both producers, image parsers and page-table
builders. This is Linux implementation parity on synthetic input, not independent
proof of signed firmware acceptance or Windows protocol compatibility.

## DMA wrapper corrections

After explicit `free()`, `DmaAllocation::as_bytes`/`as_bytes_mut` previously passed
a null pointer to Rust slice constructors. Even a zero-length Rust slice requires
a nonnull aligned pointer. These methods now return real empty slices after free.
Allocation also rejects sizes greater than isize::MAX before calling NT, honoring
Rust's slice/pointer extent contract independently of NT's SIZE_T parameter.

`tools/check_dma_boundary.py` executes the actual kernel DMA wrapper with a dirty
host allocation and mocked NT functions. Three tests verify exact zeroing and tail
guards, all three cache modes, original-size/cache cleanup, explicit/free/drop
idempotence, valid empty views after free, invalid input before allocation, OS
allocation failure, physical-address failure cleanup and successful retry.
The test and source-hashed JSON are retained in `target/wdk-validation/`.

These tests do not prove DMA quiescence. Freeing memory still requires proof that
firmware/engines no longer access it. `MmGetPhysicalAddress` also does not establish
a usable device address under Windows DMA remapping. Those native ownership and
platform obligations remain unresolved.

## Native integration remains blocked by implementation gaps

Source inspection of `GspRuntimeSession::try_start_live` shows:

1. Ada is rejected before CC reads, firmware loading and new DMA allocation; no
   Ada signed FWSEC/booter execution path is connected.
2. The existing Blackwell path aliases FMC, Radix3 and signature addresses to one
   fixed 64 KiB allocation, without uploading the required independent payloads.
   The serializer above is a prerequisite; it is **not yet wired** into that path.
3. The loader supplies an ELF64 GSP container to `parse_fmc`, which expects a
   separate ELF32 FMC container. A valid ELF64 GSP container cannot satisfy that
   parser's class check. A verified source/provisioning path for the separate
   signed FMC/boot artifacts is required; reinterpretation is not a fix.
4. WPR metadata/FMC argument bytes are computed locally in the transport but are
   not copied into the corresponding DMA allocations before firmware handoff.
5. The legacy R620 initialization exchange still needs replacement with the
   version-correct GMCAPI configuration/system-info/static-info exchange.
6. Failure and stop/remove paths release DMA without a verified live quiesce
   sequence. Software-state rollback cannot prove hardware stopped DMA.

Connecting only the new serializer would leave the other defects intact. No
register sequence, signed-artifact substitution or fabricated firmware-ready
response has been added to hide these gaps. Native allocation/paging/submission,
display/CUDA correctness, laptop power transitions, WDK signing and isolated
Windows validation also remain required.

Payload checkpoint (before native session/loader and Ada artifact additions):
formatting and Clippy passed. Current workspace count and image digest are in
[the Ada artifact audit](ada-boot-artifacts.md).
There are additionally three PCI and three DMA host-boundary tests, one negative
mapping check, 363 WDK layout/constant facts, 60 callback ABI shapes and four
negative signature checks. The actual Windows AMD64 kernel cross-build links the
official WDK libraries and passes PE hygiene: 71,168 bytes, 29 ntoskrnl imports,
largest detected stack frame 712 bytes, zero forbidden SIMD instructions.
Unsigned image SHA-256:
`3678ee8d3eadb32f39f31529699a68dc5d30ba4a658b6d47fb1d140bb9b69696`.
This is not an installable RTX 4050 release.
