# Ada Booter and RISC-V image preparation

`gpu/boot_artifacts.rs` implements two missing preparation stages for a future
Ada backend. It contains safe `no_std` Rust and borrows external artifact bytes.
It does not run firmware, access MMIO/fuses, allocate DMA, authenticate signatures
or establish Windows/GPU support. The native Ada startup guard remains in place.

## Source and layout evidence

- Linux [`gpu/ga10x_gsp.rs`](https://github.com/debayan888/nvdriver/blob/5879d3b33b13a10df22b403927027ca7c19111af/src/nvidia/src/gpu/ga10x_gsp.rs),
  MIT, pinned at `5879d3b33b13a10df22b403927027ca7c19111af`:
  `parse_booter`, `HsUcode::signature_index` and `parse_riscv_bootloader`.
- NVIDIA public modules, MIT, pinned at
  [`f6913565e860631c94879f463d0f3e0a7e7da9e2`](https://github.com/NVIDIA/open-gpu-kernel-modules/tree/f6913565e860631c94879f463d0f3e0a7e7da9e2),
  version 620.85.02: `src/nvidia/arch/nvalloc/common/inc/rmRiscvUcode.h`
  and generated `kgspGetBinArchive{BooterLoadUcode,BooterUnloadUcode,GspRmBoot}_AD102`.
- Linux v6.16 nouveau `include/nvfw/{fw,hs}.h`, MIT, for the NVFW binary,
  heavy-secure v2 and application-load headers. These references live outside
  the Windows checkout; the checker records their content hashes.

The compiled external-header probe checks 50 scalar-layout facts and compares
four Rust descriptor-size constants. This is separate from the 366 WDK facts;
these firmware headers are not Windows DDI declarations. Booter parser field
results and error ordering are additionally compared with Linux.

## Implemented behavior

`parse_booter` preserves the Linux production HS v2 format and bounds/error
ordering, including indirect patch, signature-count and app-header pointers.
`BooterPlan::from_blob` additionally requires wrapper version 1 and an explicit
fuse-register value. The shared signature selector chooses an existing signature;
unavailable versions fail. It never reads or changes a fuse. `write_image`
prechecks the output length, copies the image, then patches the selected
signature into its bounded destination. Source bytes and the destination tail
are preserved. A plan's validated internal fields cannot be mutated by callers.

`RiscvBootImage` accepts an explicit image/descriptor pair or a version-1 NVFW
wrapper. It requires the full known v5/v6/v7 prefix (84/92/96 bytes), bounds the
v7 flexible debug-descriptor array with checked multiplication, and checks the
monitor manifest/data/code ranges against the image. Debug-buffer end offsets
refer to TCM, so they are not incorrectly interpreted as file offsets. Returned
metadata is the monitor subset of the public descriptor. Other descriptor fields
are neither executed nor interpreted as a complete hardware configuration.

Unlike the older Linux helper, unknown/raw formats do not receive guessed zero
offsets, future descriptor versions are rejected, and complete region sizes are
checked. These are deliberate input-validation differences; valid supported
wrapper output matches Linux. The rounded NVFW `bin_size` is not file length:
the Linux extraction format can declare 256-byte rounding without storing that
padding. Actual descriptor and image extents are bounded against the slice.
The destination image allocation is rounded to 4 KiB, with only padding cleared.
Copies use scalar stores to avoid introducing runtime CRT copy dependencies.

## Offline results

Five new integration tests cover signature selection, immutable inputs,
destination canaries, insufficient output without mutation, every truncation of
the synthetic containers, known descriptor versions/flexible arrays, indirect
pointer corruption and full-range failures. At this v0.7 checkpoint: **81 tests**
(44 unit and 37 integration), formatting and Clippy pass.

The differential checker passed:

- 29,312 synthetic Booter parse/result comparisons, including every truncation
  of one container and structural-word mutations across 144 valid fixtures.
- 1,296 synthetic signature selections and 837 complete prepared-image byte
  comparisons. Missing versions are compared as errors.
- 36 synthetic RISC-V image/offset/padding comparisons.
- Public AD102 production Booter Load (57,600 image bytes), Booter Unload
  (41,984 bytes), and RISC-V image/descriptor (36,864/84 bytes). Load/unload
  preparation matched Linux for explicit fuse inputs 0 and 1 and rejected 2;
  RISC-V image/monitor offsets and padding also matched.

Public generated bindata is decoded only into an external temporary directory
and deleted after comparison. Packed integer padding is bounded; raw deflate
output is size limited and its retained gzip CRC32/ISIZE trailer is checked.
Reports contain source/artifact hashes and sizes, never firmware bytes. No
headers, vendor artifacts or compiled C probe are included in the source bundle.
Those CRC checks establish extraction integrity, not firmware authenticity.

Reproduce with the identified external references available:

```sh
cargo test --locked -p nv-win-core --test boot_artifact_preparation
python3 tools/check_boot_artifacts.py \
  --linux-root /workspace/nvdriver \
  --open-gpu-root /workspace/nvdriver-reference/ogkm \
  --nouveau-headers /workspace/nvdriver-reference/nouveau
```

The source bundle retains the source-hashed report as
`offline-evidence/boot-artifacts-parity.json`. Reference checks require those
external trees; ordinary synthetic workspace tests do not.

## Remaining native work

AD102 is a shared Ada resource family in the Linux reference, which maps Ad10x
to `nvidia/ad102/gsp/`. Parsing that public resource does not prove release/OEM
compatibility or signature acceptance on the user's AD107 RTX 4050 Laptop.
Matching user-owned artifacts, VBIOS acquisition, actual fuse values, SEC2/FWSEC
execution, WPR placement and version-correct GSP initialization still need native
integration. Existing filename selection and successful cross-linking do not
implement those steps. This preparer is not called by `NativeGspSession`.

The v0.7 unsigned cross-build is 74,752 bytes, with 30 kernel imports, a largest
detected stack frame of 920 bytes and no forbidden SIMD instructions. SHA-256:
`33bb6842329b9c1eae5a3be078d83b956957f220adbe403a225795a0c1d90173`.
This is compilation/PE evidence only. Native Windows validation/signing, live
firmware startup, rendering/CUDA correctness and laptop power/recovery remain
unrun. No hardware or performance claim follows from these results.
The subsequent WPR handoff implementation and current build digest are in
[the handoff audit](ada-wpr-handoff.md).
