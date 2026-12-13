# Ada HS staging, start and halt: offline implementation

The 0.16 checkpoint adds a safe `no_std` implementation of the public GA102+
HS launch helper. Native Ada startup remains unsupported. No firmware, kernel
driver or GPU was executed; a returned halt is not an authentication, role-success
or driver-readiness certificate.

## Reference and sequence

The reference is NVIDIA open-gpu-kernel-modules
`f6913565e860631c94879f463d0f3e0a7e7da9e2` (620.85.02). The oracle compiles the
complete `kgspExecuteHsFalcon_GA102`, its DMA/PKC helpers and the public Turing
context-disable, CPU-start and halt functions. Generated ucode variant declarations,
register headers and NV status definitions come from that external tree. RM
objects, descriptor addresses, register transport and time are mocks. The supported
path uses physical sysmem and untagged DMEM; it does not cover every boot variant.
No reference C, SDK header or signed firmware bytes are copied into this repository.

`HsLaunchPlan` checks image/DMA geometry and requires the signature patch point
to lie in the loaded DMEM fragment. Staging enables physical/no-context FBIF,
clears DMACTL, selects coherent physical sysmem, transfers IMEM then DMEM,
programs four PKC parameters, sets BOOTVEC and writes optional mailboxes. The
TRANSCFG RMW masks only target/memory-type bits (`7`), preserving bit 16; the
microcode ID is masked to its published eight-bit field.

Only successful staging returns a non-Clone token borrowing the plan and mutable
I/O. Consuming it selects CPUCTL or CPUCTL_ALIAS from the actual alias-enable bit,
starts once and waits with monotonic time and read bounds. Ordinary local halt
timeouts retain requested mailbox diagnostics, as in the public helper. Transport
or clock errors stop immediately, including a provider returning TIMEOUT; they
are distinguished from the local deadline. A diagnostic error stops further reads
and preserves a primary halt timeout. Poison control reads and regressing time
are rejected. There is no automatic reset, restart or retry after an error.

## Ownership and preflight

`PreparedHsLease` binds a plan to the native prepared image's retained descriptor
and actual logical ADL address, borrowing its allocation owner. The currently
supported Booter Load/Unload and scrubber profile requires the exact SEC2 mask
`1`; unsupported or ambiguous engine profiles fail before any GPU operation.
Preparation validates all three launch leases and releases all allocations on
failure. The external production Booter Load/Unload and scrubber records also
pass the profile and loaded-signature checks without executing those bytes.

Normal Rust borrows prevent closing/dropping the owner while the lease is still
used and prevent competing mutable I/O while the staged token is live. They do
not prove hardware has stopped after the token is consumed. Before future use,
the caller must establish exclusive engine ownership, completed reset, coherent
publication, valid signatures/platform policy and DMA lifetime. Partial DMA or
CPU failure can leave hardware active: backing must not be freed or reused until
quiescence is proven. The native orchestrator and recovery protocol are unfinished.

## Evidence and reproduction

- Ten core tests cover both engines, alias modes, optional mailboxes, exact
  ordering, 42 injected I/O/clock cutpoints, timeout diagnostics and invalid inputs.
- All 432 complete traces match the compiled public helper, including 304 timeout
  cases. Twenty-one compiled constant/status checks and two deliberate negative
  changes detect clearing bit 16 and ignoring CPU alias selection.
- Five actual native preparation host tests cover nine-buffer bytes/addresses,
  27 object acquisition failures, two private allocation failures, budget/alias/
  geometry checks and new engine/signature rejection with complete cleanup.
  Four compile-fail checks reject premature close/drop, repeated start and
  competing I/O; corresponding valid programs also compile.
- A compile-only Windows PE retains the new plan, complete sequence and native
  lease sequence through exported shims: 21 exports, 24,064 bytes, maximum detected
  frame 616 bytes, two NT and two HAL imports, no forbidden instructions. The
  image is deleted after audit, never executed or staged as a driver.
- The six-step Linux cross-build gate passes: 120 workspace tests, both Clippy
  passes, formatting, resident PE audit and seven PE-gate self-tests. The resident
  image remains 76,288 bytes with a 920-byte maximum detected frame; its unfinished
  startup does not retain the new sequence, hence the separate probe.

```sh
cargo test --locked -p nv-win-core --test falcon_hs
python3 tools/check_falcon_hs.py --open-gpu-root /path/to/pinned/ogkm
python3 tools/check_ada_preparation.py
WDK_KM_LIB_DIR=/path/to/wdk/km/x64 python3 tools/check_wddm_memory_codegen.py
```

Source-hashed reports are in `reports/ada-v0.16/`. [Windows-host CI](https://github.com/debayan888/nvdriver/actions/runs/48730895406) passes
the six-step offline gate and seven host-mock suites at `a37e6c68`.
These are offline or host tests, separate from kernel/GPU execution.

## Remaining integration

The restricted `NativeFalconIo` allowlist is unchanged: FBIF, PKC, BOOTVEC,
mailbox and CPU-start access remain excluded. Nothing calls this new sequence
from StartDevice. FWSEC/VBIOS/fuse acquisition, verified artifact/release selection,
scrubber and role-specific success checks, GSP bootstrap, coherent DMA lifecycle,
remove/reset/power synchronization and full WDDM display/compute work remain.
No voltage/power/clock limits were changed. Colors, thermals, stock performance
and recovery remain untested on hardware; no installable build is justified.
