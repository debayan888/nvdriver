# Restricted native Falcon I/O and timing boundary

The v0.15.2 checkpoint implements `kernel-wddm/src/falcon_io.rs`, checked mapped
register access and an explicitly cross-platform offline gate. Native startup
still rejects Ada live initialization. No device was mapped, reset or loaded in
this work; the new adapter is not invoked by StartDevice.

## Native contract and restrictions

Attachment borrows one genuine mapped GSP/SEC2 engine and a caller-owned
cancellation flag, validates mapping coverage/positive budgets and caches QPC's
frequency/origin. It queries the timer but performs no MMIO during attachment.
The caller must own the OS resource/engine exclusively at PASSIVE_LEVEL, exclude
removal/full-chip reset/concurrent MMIO/DMA, and cancel before teardown. The flag
is not a device-presence detector or lock and cannot abort an in-flight access.

Only the already-reviewed reset/DMA registers for the chosen engine are exposed.
Wrong engine, unaligned/unlisted addresses and CPU-start/voltage/power/clock
controls are rejected before timer/MMIO access. Accesses check cancellation,
whole-session elapsed time and an operation budget. Observed cancellation stays
latched even if the caller later clears the flag. Invalid register words (all
ones or the known PRIV prefix) are errors, never ready bits. This does not prove
bus presence or an electrically/thermally safe complete boot path.

The existing PCI wrapper now has checked read/write methods. On AMD64 a compiler
RW barrier precedes a volatile read and a full fence follows a volatile store,
matching WDK 10.0.26100's inline READ_REGISTER_ULONG/WRITE_REGISTER_ULONG contracts.
These APIs are inline for AMD64, so no nonexistent register-helper import was
introduced. The old infallible interface preserves its sentinel/no-op error
behavior; the new adapter uses the checked results. A memory fence alone does
not establish posted-write completion or GPU DMA coherency.

QPC is monotonic, fixed-frequency and system-wide by the WDK contract. Negative
or regressing counters and invalid frequencies are rejected. Time is relative to
attachment, avoiding overflow from multiplying the absolute boot counter. Exact
floor(ticks*1e6/frequency) uses a fast checked u64 product and a 20-bit quotient/
remainder fallback for extreme frequencies, with no FP or u128 division helper.
One-microsecond KeStallExecutionProcessor steps remain below the documented
short-stall guidance. Appropriate scheduling/time/IRQL policy remains a caller
obligation; external callbacks cannot be made bounded by arithmetic alone.

The reference is complete external WDK/SDK 10.0.26100 plus Microsoft DDI docs at
`7515063cea4c9e98db6a92986c5b4ddb0463fd16` for QPC, stall and register access.
No SDK headers are distributed. Documentation is a contract, not observed device
execution.

## Verification

Five tests execute actual native I/O, PCI and clock code on guarded host RAM and
mocked NT mapping/QPC/stall functions. They cover attachment/budget/frequency
errors, engine/direction allowlists, denied-access side effects, cancellation
latching, poisoned reads through the reset API, checked bounds/post-unmap,
clock regression, elapsed/operation limits and one-microsecond stalls. **100,030**
valid integer conversions match an independent host u128 reference, including
extremes/overflow. Two temporary regressions (allowing forbidden writes and
losing fractional microseconds) must fail their intended runtime assertions.

A Windows-target compiler probe uses actual Rust NT declarations/PCI methods and
complete WDK headers. QPC returns i64 with one pointer argument in both machine
ABIs; stall is void with one i32 argument. Three LARGE_INTEGER/i64 layout facts
and four read/write ordering checks match. This checks machine ABI/instruction
ordering, not pointer ownership or real IRQL/lifecycle behavior.

A compile-only native PE retains 18 exports, including attachment and every new
operation. It is **19,456 bytes**, imports two NT and two HAL functions, has a
largest detected frame of **616 bytes**, and no forbidden instructions/CRT
helpers. It is deleted without execution. Per-function frames are not real call-
depth proof. The resident unsigned image is **76,288 bytes**, 30 NT imports,
largest detected frame 920 bytes; its hash is in the build manifest. The
unfinished resident link omits unused preparation code, hence the separate probe.

Current overall evidence: 110 workspace tests, 43 standalone native-boundary host
tests, selected reference/ABI checks and the six-step offline gate pass. The
PowerShell gate now supports an explicit Linux -CrossCompile mode, reports its
host/scope, hashes its source inputs, adds kernel Clippy and audits before staging.
Implicit native mode on Linux is refused. Native Windows-host build is a separate
CI target; Windows kernel/GPU execution remains unrun even if that build passes.

```sh
python3 tools/check_falcon_io.py
python3 tools/check_native_falcon_abi.py --wdk-include /path/to/wdk/Include/10.0.26100.0 --sdk-include /path/to/sdk/Include/10.0.26100.0
```

Boot acceptance, actual stock baselines, display/color correctness, thermal/
power measurements, signing, isolated Windows/GPU tests and tested rollback are
still required. See [the boot/recovery plan](../docs/BOOT_AND_RECOVERY.md). There is
no installable candidate, measured speedup or hardware-limit bypass in v0.15.2.
