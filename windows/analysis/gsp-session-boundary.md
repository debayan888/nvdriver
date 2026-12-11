# Native startup-session failure handling

Evidence **[A][V]**: the actual `kernel-wddm/src/gsp_session.rs` and `dma.rs`
compiled and executed on the Linux host, with NT allocation, firmware loading
and MMIO replaced by explicit mocks. No Windows kernel, device file, physical
GPU, firmware execution or real DMA occurred.

This records the v0.5 session checkpoint. Later directory/file-reader changes and
current image hashes are recorded in [the loader audit](firmware-loading.md).

## Implementation changes

`try_start_live` now propagates the existing CC/MMIO probe error. It previously
discarded that error, so a u32::MAX bus-failure read could be followed by file
loading and allocation. Failure now returns before either operation.

The FMC parser also runs before acquiring DMA buffers. A normal ELF64 GSP
container fails the current ELF32 FMC check without allocating eleven buffers.
This preserves the error while removing unnecessary resource acquisition. It
does not resolve the missing separate-artifact provisioner.

DMA preparation now stops at the first allocation failure and releases the
acquired prefix. It no longer attempts every remaining allocation after NT has
already failed one. Preparation lives in a separate non-inlined helper to keep
its temporaries separate from firmware parsing/boot locals on the kernel stack.

These changes introduce no new register addresses, firmware commands or live
startup path. The caller still must prove previous GPU DMA is quiesced before
releasing buffers; that obligation is now explicit in the unsafe method contract.

## Actual-session tests

Run `python3 tools/check_gsp_session_boundary.py`. Five tests pass:

1. Session pool-allocation failure and null destruction acquire no resources.
2. Ada, Turing, Ampere and missing-firmware inputs are rejected without calling
   the firmware loader, allocating DMA, or reading/writing the mock MMIO boundary.
   This covers the session; adapter identity probing occurs separately upstream.
3. A failed MMIO probe returns INSUFFICIENT_RESOURCES after one read, with no
   firmware load, DMA allocation or MMIO write.
4. Missing and incompatible firmware fail cleanly and permit retry. A valid
   synthetic ELF64 GSP container fails the FMC class check before any DMA call.
5. Each of the **eleven DMA allocation positions** is failed in turn on the
   same session. At position N (zero-based), only N+1 allocations are attempted;
   exactly N acquired buffers are freed. All Option fields are empty, ready is
   false, software phase is Reset, and no MMIO write occurred. A subsequent
   all-allocated synthetic ELF32 FMC fails the separate ELF64 GSP parser, frees
   all eleven allocations, and does not become a false ready session. Repeated
   release and final context destruction do not double-free.

The NT mock uses dirty host allocations with tail guards, checks cache policy,
requested sizes/tags and unknown/double frees, and records ownership. The
firmware mock returns generated fixtures only. The actual Windows file-reader
implementation is outside this test's boundary.

One negative regression check restores the old discarded-MMIO-error line in a
temporary source copy. The exact session test must fail at runtime; an unrelated
compile error is not accepted as a detected regression. The real checkout is
unchanged by that mutation. JSON output records hashes of the session, DMA/NT
source, core helpers and harness/fixture.

## Build result and remaining limits

The actual AMD64 kernel cross-build links the official WDK libraries and passes
the PE gate: 74,240 bytes, 29 ntoskrnl imports, largest detected stack frame
920 bytes, zero forbidden SIMD instructions. Unsigned image SHA-256:
`12c66fe94502d74824a2cb142b39cfe21e08963af62a83f39b274507fd183496`.
This is a per-function static frame check, not a Windows runtime stack-depth proof.

The workspace remains at 76 passing tests; the standalone harnesses add three
PCI, three DMA and five session tests. WDK ABI checks and payload/Linux comparison
results remain separately documented. Evidence is in `target/wdk-validation/`.

There is still no connected Ada signed-FWSEC/booter path, correct native boot
payload handoff, current GMCAPI initialization, working display/CUDA or verified
live teardown. In particular, testing pre-launch allocation cleanup does not
establish safe release after firmware starts accessing memory. See
[the integration-gap audit](gsp-payload-and-dma.md). Native Windows validation,
signing and isolated GPU bring-up remain unrun. Do not install the development
image on a working laptop.
