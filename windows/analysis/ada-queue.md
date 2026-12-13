# Initial Ada queue backing and RMARGS · v0.26

## Scope

The new `QueuePlan` prepares the shared page table and the first
GSP_ARGUMENTS_CACHED record for physical normal boot. It uses the public
620.85.02 silicon defaults with no registry queue-size override, no optional
profiler, state monitor, external bindata, heap or context dump descriptors,
and no suspend or recovery updates. It assumes normal local framebuffer
operation. We have no evidence yet that this subset suffices on the laptop.

## Layout

The public _getMsgQueueParams and GspMsgQueuesInit functions in
message_queue_cpu.c at f6913565e860631c94879f463d0f3e0a7e7da9e2
give the following geometry. Offsets are relative to the shared CPU mapping.

| Offset | Bytes | Use |
|---|---:|---|
| 0x00000 | 4096 | 193 little-endian 64-bit GPU addresses including the table's own page, then zero padding |
| 0x01000 | 262144 | Command queue backing |
| 0x41000 | 524288 | Status queue backing |

The plan accepts up to 193 page-aligned DMA runs in logical order. It checks
address overflow, exact coverage and aliases within the mapping and against
the [LibOS regions](ada-libos.md). The first page address supplies the shared
memory address. Both output lengths are checked before clearing either.
Preparing a live queue would destroy messages. This API is for fresh pages.

The separate 4 KiB RMARGS page starts with the 200-byte structure in
gsp_init_args.h. The initial record follows kgspPopulateGspRmInitArgs_IMPL
in kernel_gsp.c. The default and DMEM stack choices request DMEM only when
paging configuration bit 5 is clear. Queue header sizes are 24 and 40 bytes
for ordinary and encrypted formats. Header and element alignments are stored
as exponents 4 and 12. Encoding an encryption flag provides no cryptography.

## Verification

Run `python3 tools/check_ada_queue.py --open-gpu-root PATH` with the external
public reference. This compiles the two public parameter and argument
functions with the public element and argument layouts. Mocks supply platform
flags, registry choices and GPU addresses. All [384 initial records](../reports/ada-v0.26/ada-queue.json)
matched across 24 stack, paging and security combinations and 16 sets of
address and instance values. Only the 200 defined bytes per record are compared.
The public queue allocator and hardware are outside that comparison.

Four Rust tests check reversed fragmented mappings, contiguous coverage,
aliases, arithmetic limits, untouched destinations on failure and flag handling.
The [compile probe](../reports/ada-v0.26/wddm-memory-codegen.json) retains
30 exports including the new methods. Its largest detected single frame
was 872 bytes. No PE was executed.

## Next integration

Bind the table, logs, RMARGS, optional OOM allocation and shared queue runs to
the existing WDDM owner. Check all prior boot buffers, cache policies, DMA
visibility, adapter lifetime and quiescence. The borrowed plans cannot prove
physical ownership. Trace msgqTxCreate before relying on command header
contents. GspStatusQueueInit needs a running firmware peer after Booter Load.
RISC-V reset, mailbox publication, RPCs and actual Windows/GPU execution remain
open. The native startup path is unchanged.
