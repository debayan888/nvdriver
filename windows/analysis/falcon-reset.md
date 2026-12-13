# Ada Falcon reset and core-selection checkpoint

This report describes v0.14. The v0.15 follow-up adds restricted native I/O/time
and mapped-register barriers; see [the native audit](native-falcon-io.md).

The v0.14 checkpoint implements the GSP/SEC2 engine reset and Falcon-selection
sequence as a fallible, bounded core API. It is **not called by native startup**.
Only scripted host register/time interfaces were executed. No GPU reset, PCI
reset, firmware execution, driver installation or Windows execution occurred.

## Reference and scope

The implementation follows public NVIDIA open-gpu-kernel-modules
`f6913565e860631c94879f463d0f3e0a7e7da9e2` (620.85.02):

- `falcon/arch/ampere/kernel_falcon_ga102.c`: pre-reset wait, HWCFG2 scrub wait,
  RISC-V selection and the recognized PRIV-error pattern.
- `falcon/arch/turing/kernel_falcon_tu102.c`: reset orchestration and the
  RISC-V-enabled predicate (the GA102 HAL overrides the other operations).
- `sec2/arch/turing/kernel_sec2_tu102.c` and
  `gsp/arch/turing/kernel_gsp_tu102.c`: per-engine reset edges and propagation reads.
- Published GA102 register headers and `falcon_common.h`.

This is the physical-silicon GA102+/Ada path. The host reference harness supplies
that HAL selection; it does not compile the full RM object graph or prove the
Windows/OEM driver takes the same path. Turing/GA100 and older pre-GSP helpers
have different reset/core-selection behavior and must not substitute for this
path. The older generic pre-GSP SEC2 aperture is not used here.

## Implemented sequence

`gpu/falcon_reset.rs` selects GSP primary/secondary bases 0x110000/0x111000 or
SEC2 bases 0x840000/0x841000. It waits for HWCFG2 RESET_READY, then applies one
engine reset assertion/deassertion, preserving other engine bits and reading the
engine register **ten times after each edge**. It waits for HWCFG2 memory scrub
to finish. If RISC-V exists and is selected, it requests Falcon selection and
waits for BCR VALID. Finally it writes the supplied chip identity to FALCON_RM.
It does not load firmware, start a CPU, classify mailboxes or set driver ready.

The pre-reset wait uses the published **150-us** silicon deadline. The public
source documents hardware that never sets RESET_READY and continues on timeout.
Our result records that condition as `pre_reset_ready = false`; genuine register,
clock or poll-step errors abort. A separate read limit detects a stalled clock
and is fatal even during pre-reset, rather than pretending 150 us elapsed.

Scrub/core-switch waits use an explicit positive timeout and read budget. Clock
regression is rejected; elapsed-time arithmetic cannot wrap. The caller provides
a monotonic clock and an appropriately bounded/IRQL-safe poll step. Blocking or
faulty external callbacks cannot be made safe by these core checks.

Failures carry both status and one of six phases: PreReset, AssertReset,
DeassertReset, Scrub, CoreSelect, ProgramRm. Every boundary error stops follow-up
access. No automatic hardware retry is attempted. The caller must establish
exclusive engine ownership, valid mappings, lifecycle/device presence and
exclusion of concurrent full-chip reset before entering this API. The native
provider and its OS/IRQL/time policy remain unimplemented.

## Deliberate stricter behavior

The public `kflcnSwitchToFalcon_GA102` is void: on timeout it logs/asserts, then
its reset caller still writes RM and returns success. Our checked API returns a
CoreSelect error and stops before RM. This is an explicit failure-policy change,
not an assertion of bit-for-bit stock Windows parity.

BCR reads matching the published PRIV-error prefix (0xbadf0000/0xffff0000) or all
ones also fail CoreSelect. The published IsRiscvSelected predicate recognizes
that prefix; its void switch routine can otherwise interpret a blocked read's
CORE_SELECT bit as Falcon. An unreadable BCR is not evidence of successful
selection. These strict cases are covered by host tests, without claiming an
observed Windows failure. Other lifecycle/access faults must be propagated by
the future native provider.

## Verification

Ten core tests cover both register maps, masked reset edges, exact propagation
reads, unavailable/already-selected/switched cores, nonfatal pre-reset deadline,
fatal read timeout, stalled/backwards clocks, scrub/core-switch timeouts, invalid
budgets and poll-step errors. All **34 I/O/time failure cutpoints** in a normal
switched-core path stop at the correct phase. Six blocked/all-ones BCR scenarios
fail without the RM write. These tests never map or open a device.

`tools/check_falcon_reset.py` extracts and compiles the actual selected public
HAL functions in a temporary host executable, with register and time scheduling
replaced by mocks. It checks **480 traces**: **440 match the public path exactly**;
**40 verify the explicit strict core-timeout difference**, including the missing
RM write and error result. The mock clock advances 50 us per timeout check and
the scrub/switch reference deadline is 100 us; those are test inputs, not claims
about real GPU timing or the production default timeout.

The tool also compares **18 compiled register/constants** with actual Rust
values, including both apertures, fields, 150-us wait, ten-read propagation and
PRIV mask/value. No reference header is copied into the checkout. Two negative
changes in temporary Rust copies (removed propagation reads and continued core
switch timeout) produce the intended trace differences. Compilation or runtime
failures do not count as negative detection.

The compile-only Windows native PE now retains 16 method exports, including the
new reset path through fallible function-pointer shims. It passes hygiene:
**18,432 bytes**, two NT imports, largest detected frame **616 bytes**, no
forbidden instructions. It is deleted without execution. Per-function stack
checks do not establish real call depth, IRQL or hardware safety.

Current overall checks pass: **110 workspace tests**, 38 standalone native
boundary/preparation host tests, workspace and Windows-target kernel Clippy with
warnings as errors, formatting, selected ABI checks and the resident Windows
cross-build/PE audit. The resident image remains 75,264 bytes with 30 NT imports,
maximum detected frame 920 bytes and no forbidden instructions. Its exact
unsigned hash is in `target/wdk-validation/build-manifest.json` and the source
archive's `offline-evidence/build-manifest.json`.

```sh
cargo test --locked -p nv-win-core --test falcon_reset
python3 tools/check_falcon_reset.py --open-gpu-root /path/to/open-gpu-kernel-modules
```

Source-hashed reports, logs and reference identities are included in the v0.14
source archive. Firmware blobs, SDK headers and an installable driver are not.
The earlier DMA/WPR/artifact evidence remains useful; see [the DMA audit](falcon-dma.md).

Native MMIO/time/lifecycle integration, FBIF/cache publication, BROM programming,
CPU start/halt, VBIOS/FWSEC provisioning, scrubber ordering and complete GSP boot
remain incomplete. Graphics/CUDA, laptop power/recovery, signing and isolated
Windows/GPU validation also remain incomplete. This checkpoint does not justify
installing the unfinished driver or claiming silicon/performance support.
