# Normal boot through FRTS · v0.24

This T08 simulation stops before the GSP RISC-V reset. The public NVIDIA
620.85.02 reference is f6913565e860631c94879f463d0f3e0a7e7da9e2.
The test combines the existing Rust register paths and WDDM ownership
code. Its expected ordering comes from reading these public routines.
There is no stock Windows trace for the combined sequence.

| Public source | Simulated behavior |
| --- | --- |
| kernel_gsp_tu102.c, kgspBootstrap_TU102, line 349 | Check SEC2 scrubber scratch, run the scrubber if needed, reset GSP for normal boot with FRTS |
| kern_vbios_tu102.c, kvbiosExecuteFwsecFrtsCmd_TU102 and kvbiosExecuteFwsecCmd_TU102, lines 1089 and 969 | Use the prepared FRTS image, require a physical GSP client outside full-chip reset, stop on execution failure |
| kernel_gsp_falcon_ga102.c, kgspExecuteHsFalcon_GA102, line 184 | Stage the GSP image, start and wait for halt with neither mailbox requested |
| kern_vbios_tu102.c, FRTS result block | Read firmware error, WPR2 high then low. Verify the retained start page |

## Decisions and boundaries

AdaDmaBacking::simulate_normal_prefix borrows the scrubber, GSP image and
expected FRTS region from one retained owner. The simulation requires the
five-file laptop plan and the 1 MiB reservation. Preparation happens before
reset so malformed inputs can fail before the first simulated I/O. Access
checks run before the scrubber, before GSP reset and immediately before HS
staging. These extra checks and single-attempt semantics are local policy.
Existing reset-ready timeout semantics remain documented in falcon-reset.md.

The attempt flag applies only to this method. Independent low-level leases
remain available. A live driver would need exclusive lifecycle synchronization,
trusted platform observations, coherent DMA publication, safe removal and
independent proof of quiescence. Dropping the retained owner strands memory.
NativeFalconIo does not implement BootSimulation. No new native permissions,
startup calls, voltage controls or thermal settings are introduced.

## Reproduction

Run `python3 tools/check_ada_preparation.py` with the pinned toolchain.
The [log](../reports/ada-v0.24/ada-preparation-tests.txt) records 192
operations when scrubbing and 79 when already complete. Injecting one fault
at each position gave the exact trace prefix through that fault. Each trial
refused a second attempt without I/O and retained ten allocations until mock
teardown. Separate cases exercise nine access refusals, halt timeout and a
firmware error. These scripts cover selected paths, not all device states.

The [x64 compile probe](../reports/ada-v0.24/wddm-memory-codegen.json)
retained 28 exports including the simulated prefix. The largest detected
individual frame was 920 bytes. The probe uses synthetic flags and callbacks.
Neither that build nor the six offline gates execute a Windows kernel driver.

Next trace reset into RISC-V and LibOS argument publication before Booter Load.
Require the correct boot arguments, processor state, status queue and init RPCs
before considering GSP readiness. Resume and GC6 have separate paths.
