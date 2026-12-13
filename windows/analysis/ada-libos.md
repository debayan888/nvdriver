# Ada LibOS 3 initial memory regions · v0.25

The new safe core module `src/nvidia/src/gpu/ada_libos.rs` prepares the
argument page and log trees for a physical Ada GPU under the public
620.85.02 release defaults. The previous five-entry queue helper remains
available for historical callers. Its CMDQ and MSGQ entries do not describe
this interface.

## Source trace

At NVIDIA f6913565e860631c94879f463d0f3e0a7e7da9e2, AD107 selects
kgspGetLogCount_520858, kgspGetLibosVersion_61db9f and
kgspHasLibosKernelLogging_e661f0 in g_kernel_gsp_nvoc.c and .h. That gives
eight logs and LibOS version 3 with kernel logging. The array follows
_kgspInitLibosLoggingStructures registration order in kernel_gsp.c
(lines 4708–4845). The LOGIDX enum names have a different order.
The release sizes come from nvrm_registry.h and the task array. This profile
excludes registry overrides, DEBUG/DEVELOP settings and virtual functions.

| Slot | Identifier | Bytes advertised with logging enabled | Address |
|---|---|---:|---|
| 0 | LOGINIT | 65536 | radix root |
| 1 | LOGINTR | 65536 | radix root |
| 2 | LOGRM | 524288 | radix root |
| 3 | LOGMNOC | 65536 | radix root |
| 4 | LOGDBG | 65536 | direct |
| 5 | LOGROOT | 4096 | direct |
| 6 | LOGRMON | 4096 | radix root |
| 7 | LOGKRNL | 65536 | direct |
| 8 | RMARGS | 4096 | direct |
| 9 | OOMRPT, optional | 16384 | direct, uncached |

Under kgspSetupLibosInitArgs_IMPL (line 8356), disabling logging zeroes the
eight log sizes and keeps their addresses. RMARGS and OOMRPT retain their
sizes. The argument page is zeroed, including all unused rows and padding.
Each 32-byte row uses the ID produced by shifting in up to eight characters,
then little-endian serialization of the ID, address and size.

## Implementation and evidence

For this first profile each radix log uses one contiguous logical DMA run
with three pages of tables before its data. This local restriction can
increase allocation pressure. The public implementation allows fragmented
log data. All specified runs must be page aligned, nonzero, exactly sized,
nonoverlapping, and have representable exclusive ends.

Run `python3 tools/check_ada_libos.py --open-gpu-root PATH` against the
external source tree. The script compiles the public ID encoder and setup
function using the public header and mocked descriptors. It supplies the
selected log profile and replaces the publication fence with a no-op.
[All 256 pages matched](../reports/ada-v0.25/ada-libos.json), including
both logging states and both OOM options. Four workspace tests cover tree
walks, zeroing, aliases, overflow and failed writes. The [compile-only
probe](../reports/ada-v0.25/wddm-memory-codegen.json) retains the writer
and log setup. Its largest single frame across 29 exports was 872 bytes.

## Remaining work

This is a descriptor layout. It neither allocates WDDM objects nor fills the
referenced GSP_ARGUMENTS_CACHED payload. Bind all runs to the retained boot
owner, reject aliases with existing allocations, provide the correct cache
policies, build the queue and RM arguments, and prove DMA visibility and
lifetime. Only then simulate RISC-V reset and programming the table address
in GSP mailboxes. The native startup path remains disabled.
