# Ada Falcon DMA planning and offline sequence verification

This report describes v0.13. The v0.14 follow-up adds checked reset/core selection;
see [the reset audit](falcon-reset.md) for current validation counts and limits.

The v0.13 checkpoint adds checked HS instruction/data transfer plans and the
GA102+/Ada Falcon DMA command sequence. These primitives remain outside native
startup: no firmware, reset, MMIO or GPU action was executed in this work. This
is a prerequisite, not a graphics/CUDA release.

## Findings from the public launch path

The Linux kernel helper at `5879d3b33b13a10df22b403927027ca7c19111af` is useful
context but does not fully preserve the current public algorithm. In particular:

- Its V3 FWSEC parser hardcodes `boot_addr = 0`, discarding IMEMVirtBase. NVIDIA's
  published V3 loader retains IMEMVirtBase separately from IMEMPhysBase. The
  launch routine uses the virtual base as instruction source offset/BOOTVEC,
  and subtracts it when calculating the DMA base.
- Its DMA helper writes the base immediately and waits for IDLE after each
  command. The published `s_dmaTransfer_GA102` first waits for queue space before
  changing either base register, waits for space before each command, and waits
  for IDLE after the transfer. The source explicitly warns that writing base or
  control registers while the request queue is full can corrupt a transfer.

References are NVIDIA open-gpu-kernel-modules at
`f6913565e860631c94879f463d0f3e0a7e7da9e2` (620.85.02):
`kernel/gpu/vbios/kern_vbios.c` (`s_vbiosFillFlcnUcodeFromDescV3`),
`kernel/gpu/gsp/kernel_gsp_booter.c`, and
`kernel/gpu/gsp/arch/ampere/kernel_gsp_falcon_ga102.c`
(`s_dmaPollCondFunc`, `s_dmaPoll_GA102`, `s_dmaTransfer_GA102`,
`kgspExecuteHsFalcon_GA102`). Register fields are checked using the published
GA102 `dev_falcon_v4.h` and `nvmisc.h`. These are public source analysis, not a
stock Windows capture. Reference files stay outside the driver repository.

## Implemented changes

The FWSEC parser now reads V3 offset **24** into `HsUcode.boot_addr`, preserving
the virtual base through immutable image preparation. Physical destination stays
in `imem_base`. A nonzero virtual/physical regression test checks both parse and
prepared metadata. The external C layout probe now checks ten selected facts,
including `offsetof(FALCON_UCODE_DESC_V3, IMEMVirtBase)`, with zero differences.

The Linux differential corpus still checks 71,634 comparisons. Its V3 comparison
explicitly checks the retained raw virtual address, then projects that one field
to Linux's zero before comparing the remaining fields. The mutation corpus now
includes that field. The report names this intentional correction; agreement
with the Linux projection is not proof that the discarded field was correct.

`gpu/falcon_dma.rs` contains immutable, checked instruction/data plans:

- IMEM base = device-logical image address + code offset - IMEM virtual base;
  source offset = virtual base; destination = physical IMEM placement.
- Untagged DMEM base = image address + data offset, source offset = zero,
  destination = physical DMEM placement. V3/Booter descriptors use invalid DMEM
  VA, so SET_DMTAG is not enabled here.
- Instruction command is 0x614; data command is 0x600 (256-byte blocks,
  ctxDma zero, read direction). The physical FBIF target/cache setup is a
  separate unimplemented launch obligation.

The constructor checks image/selected-signature descriptor ranges, owned extent,
256-byte alignment, subtraction/addition, the 49-bit source-address encoding,
24-bit destination offsets and 32-bit source-offset extents. It rejects values
that would otherwise be silently truncated. The block loop permits the last
legal source/destination block without incrementing an unused counter past its
representable end.

The I/O trait returns errors on both reads and writes. Execution validates the
aperture/budget, performs the documented queue/base/command/idle sequence and
stops immediately on I/O failure or timeout. `max_reads` bounds each polling
phase; it is **not an elapsed-time limit**. A future native provider needs real
time/IRQL policy, valid ordered mappings and exclusive engine ownership.

The Ada preparation owner retains the three HS descriptors used to build its
Booter Load/Unload/scrubber images. It derives plans from those descriptors and
the actual contiguous ADL address and validates all three before returning
success. Callers cannot substitute an unrelated descriptor into that API.
Closed owners reject planning. A returned plan does not extend the owner's
lifetime or establish coherency, authentication or DMA ownership.

## Verification and limits

Seven new core tests cover geometry, exact queue/register ordering, initial and
later queue/idle timeouts, all twelve I/O failure cutpoints in a two-block
transfer, invalid ranges/budgets, and final legal offset/high-address encodings.
The existing four native preparation host tests additionally check descriptor/
ADL binding and closed-owner rejection; all 27 acquisition failure/retry paths
and two private allocation failures continue to pass.

`tools/check_falcon_dma.py` extracts and compiles the **actual three public DMA
helpers** into a temporary host program with mocked register/time boundaries.
It compares complete reads/writes/statuses across **768 synthetic cases**,
including **272 timeout cases**. Geometry is mapped explicitly by the host
harness, not extracted from the entire public launch routine. Two negative
changes in temporary Rust copies (skipped initial queue guard and missing virtual
base subtraction) produce the intended trace differences. Compilation/runtime
failures do not count as successful negative detection. No C driver code or
reference headers are copied into the source bundle.

The compile-only Windows native PE retains the new core/native methods through
15 exports. It is 16,896 bytes, has two NT imports, a largest detected frame of
616 bytes and no forbidden instructions. It is deleted without execution. This
catches methods omitted by the unfinished resident miniport link, but proves
neither runtime stack depth nor Windows/GPU correctness.

Overall current results: **100 workspace tests**, 38 standalone native-boundary
host tests, workspace and Windows-target kernel Clippy with warnings as errors,
formatting, selected ABI checks and the resident cross-build/PE audit pass.
The resident image is 75,264 bytes, 30 NT imports, largest detected frame 920
bytes; its exact unsigned digest is in `target/wdk-validation/build-manifest.json`
and the source archive's `offline-evidence/build-manifest.json`.

```sh
cargo test --locked -p nv-win-core --test falcon_dma --test fwsec_preparation
python3 tools/check_falcon_dma.py --open-gpu-root /path/to/open-gpu-kernel-modules
python3 tools/check_fwsec_layout.py --open-gpu-root /path/to/open-gpu-kernel-modules
python3 tools/check_fwsec_linux_parity.py --linux-root /path/to/nvdriver
```

Reset/core selection, FBIF/cache publication, BROM parameters, CPU start/halt,
FWSEC/VBIOS provisioning, scrubber ordering, native time/synchronization/power
handling and full GSP startup remain incomplete. Native startup still rejects
Ada live initialization. No Windows VM, physical GPU, display, CUDA or performance
validation was performed. This source checkpoint is not an installable release.
