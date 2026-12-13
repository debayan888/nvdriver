# Ada SEC2 role checks, v0.17

This checkpoint implements the scrubber, Booter Load and Booter Unload wrappers
in the safe core. Native Windows startup still rejects Ada initialization.
The test transport supplies register values, reset outcomes and firmware results.
A successful role check alone cannot establish GSP readiness.

## Public reference and comparison

The external reference is NVIDIA OGKM f6913565e860631c94879f463d0f3e0a7e7da9e2.
The host tool compiles the complete scrubber wrapper and completion predicate
from kernel_gsp_ad102.c, the three Booter helpers from kernel_gsp_booter_tu102.c,
and the WPR2 predicate from kernel_gsp_tu102.c. It uses the published Ada GC6 and
Turing framebuffer and mailbox definitions. The RM graph, reset, HS call,
register reads and lifecycle flags are simulated. Diagnostic reads record their
addresses. The comparison checks order, arguments, skip decisions and status.

Run from windows with the pinned Rust toolchain and a host C compiler.

```sh
python3 tools/check_ada_roles.py --open-gpu-root /path/to/ogkm
cargo test --locked -p nv-win-core --test ada_hs_role -- --test-threads=1 --nocapture
```

Of 2,634 traces, 2,514 match exactly. In the remaining 120 cases, public unload
uses NV_ASSERT_OK on reset. The comparison models its nonfatal assertion path.
Rust returns the reset error immediately and issues no further I/O. Ten compiled
constants match. Mutating the reference handoff comparison and checking the wrong
mailbox each caused a detectable mismatch. The independent role comparison
stops at the reset and HS boundaries. Separate integration tests compose the
actual Rust reset and HS implementations over scripted I/O.

## Decisions and limits

- Scrubbing checks the high three scratch bits against threshold three before
  deciding to skip. After execution the same check must pass.
- Booter inputs use both halves of the argument. Both requested reads must
  complete, and mailbox zero must report zero. The second word is diagnostic.
  A missing or failed requested read and a poisoned control word fail closed.
- Unload rejects full-chip reset before reading WPR2. A down WPR2 skips the
  operation. Successful GC6 entry requires WPR2 to stay up. Ordinary unload
  requires it down. Caller flags only describe a snapshot. Before native use
  a lifecycle owner must exclude concurrent removal, reset and power changes.
- The direct core adapter and wrappers require both SEC2 selection and the
  exact supported image mask. The check runs before staging. An engine mask
  alone does not identify which of the three firmware roles the caller supplied.
  Future native code must bind the role to its actual prepared owner and retain
  all backing until quiescence, including on timeouts.
- The retained-method Windows probe selects a prepared lease by role and uses
  the owned metadata argument for normal load. The probe has 22 exports,
  27,648 bytes and a 616-byte largest detected frame. It was deleted after
  inspection. The native allowlist and StartDevice remain unchanged.

See [the reports](../reports/ada-v0.17/) and [the task board](../handover/TASK_BOARD.md).
