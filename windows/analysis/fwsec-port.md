# FWSEC preparation port: evidence and scope

This report describes the initial port. The v0.13 follow-up corrects V3 virtual
instruction address retention and makes the intentional Linux difference explicit;
see [the Falcon DMA audit](falcon-dma.md). Current coverage is 13 FWSEC tests,
ten compiled layout facts and 100 workspace tests.

This implements an offline prerequisite for RTX 4050 Laptop/Ada initialization.
It does not execute firmware, allocate DMA, change registers, initialize WDDM,
or establish rendering/compute support.

## References

- MIT-licensed Linux `gpu/ga10x_gsp.rs` at
  `5879d3b33b13a10df22b403927027ca7c19111af`. VBIOS discovery, V2/V3 layouts,
  signature choice, generic-loader descriptor and DMEM patch logic are ported
  into `src/nvidia/src/gpu/fwsec.rs`, with attribution retained.
- Linux `analysis/gsp-620-claim-audit.md`, sections 5–6, records the FWSEC audit
  and its limitations.
- NVIDIA's published open modules at
  [`f6913565e860631c94879f463d0f3e0a7e7da9e2`](https://github.com/NVIDIA/open-gpu-kernel-modules/tree/f6913565e860631c94879f463d0f3e0a7e7da9e2),
  `NVIDIA_VERSION = 620.85.02`:
  `src/nvidia/src/kernel/gpu/vbios/kern_vbios.c` (V2/V3 definitions), and
  `src/nvidia/src/kernel/gpu/vbios/arch/turing/kern_vbios_tu102.c`
  (native command structures, `s_vbiosPatchInterfaceData` and
  `kvbiosPrepareFwsecCmd_TU102`).

The public reference is outside the driver checkout, at
`/workspace/nvdriver-reference/ogkm`. No proprietary firmware, SDK headers or
reference binaries were added to the Windows repository. Matching this source
version does not prove compatibility with every Windows firmware package.

## Implemented behavior

The port walks PCI VBIOS images/BIT entries and selects production FWSEC records.
It filters V2 versus V3 so Ada can skip a Turing descriptor, validates image and
signature ranges, and selects an existing signature from a supplied fuse value.
It never changes fuses or bypasses GPU signature verification.

`FwsecV3Plan::from_vbios` borrows the ROM, validates the command and selected
signature's descriptor bounds, and retains an immutable plan. `write_image`
copies IMEM/DMEM into caller-owned storage, applies the command using raw DMEM
bounds, then installs the selected signature bytes. This ordering follows the
published prepare routine. Returned metadata identifies the used extent,
signature index and DMEM command location. Discard output on error.

The low-level patch preserves the native two-entry minimum, fixed four-byte
header/eight-byte entry walk, 64-byte mapper extent, `init_cmd` at offset 44 and
last-entry-offset bounds check. It additionally bounds the actual copy. FRTS
uses a native 48-byte structure (44 meaningful bytes plus padding); SB uses
24 bytes. FRTS region size is 1 MiB in 4 KiB units. Padding is not a field.

One defensive difference: signature selection on a manually constructed
`HsUcode` with zero signatures returns an error. Linux assumes prior validation
and can underflow on that invalid input. Valid inputs retain the same behavior.

## Verification

- 12 FWSEC tests cover complete synthetic V3 image preparation, signature-array
  bounds, raw versus padded DMEM, architecture selection, V2 loader layout and
  a 2,048-case deterministic malformed-input sweep.
- 71,634 differential comparisons passed against Linux for discovery, parsing,
  loader descriptors, signature selection and DMEM bytes/statuses. The corpus
  includes every truncation of an 8 KiB synthetic ROM and 4,096 mutations.
  Agreement with Linux is not independent proof of hardware/stock-driver parity.
- A compiled C probe checked 9 layout/constants against declarations extracted
  from the identified NVIDIA source, with zero differences.
- Full checks passed: 56 Rust tests, formatting, Clippy, Windows kernel-crate
  cross-build and 7 PE-gate self-tests.

From the Windows repository root, with the external reference trees present:

```sh
cargo test --locked -p nv-win-core --test fwsec_preparation
python3 tools/check_fwsec_linux_parity.py --linux-root /workspace/nvdriver
python3 tools/check_fwsec_layout.py --open-gpu-root /workspace/nvdriver-reference/ogkm
```

The tools print source hashes for attribution. Reference checks do not fetch or
alter reference code and are optional for contributors without those trees.

## Remaining integration

The plan is not wired into `GspRuntimeSession`. Ada FWSEC/SEC2 booter execution,
VBIOS acquisition, framebuffer/WPR placement, DMA ownership/cleanup and the
version-correct handshake still need implementation and target evidence.
Do not execute the existing Blackwell2 FSP sequence on Ada.

The Linux audit also identifies a separate R620 issue: the old
`GSP_SET_SYSTEM_INFO -> INIT_DONE -> GET_GSP_STATIC_INFO` boot handshake is
replaced by GMCAPI initialization in the public source. The Windows transport
still contains the old sequence. Its synthetic tests do not establish R620
readiness; resolve this before connecting live Ada initialization.

No Windows, GPU, throughput, thermal, power, display or silicon-unlock claim is
made by this port.
