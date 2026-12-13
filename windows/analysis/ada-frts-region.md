# Ada normal boot FRTS reservation

The previous laptop helper accepted an arbitrary FRTS offset. Its low
12 bits would be dropped when converting to pages, and the command could
describe a different range from the write-protected region (WPR) metadata.
The v0.22 laptop helper accepts only a region derived from an Ada handoff.
RestoreBootState remains separate. No command is executed.

## Reference and scope

At NVIDIA open modules f6913565e860631c94879f463d0f3e0a7e7da9e2,
generated/g_kernel_gsp_nvoc.c routes Ada to kgspGetFrtsSize_TU102.
In kernel_gsp_tu102.c that function returns 256 pages of 4096 bytes.
kgspPopulateWprMeta_TU102 subtracts this size from the aligned WPR end.
kgspBootstrap_TU102 uses the metadata offset for normal boot, after any
required scrub and before switching to RISC-V. The resume path differs.
In kern_vbios_tu102.c, kvbiosPrepareFwsecCmd_TU102 writes a 32-bit start
page, fixed size and framebuffer media type. See the [ROM audit](ada-rom-snapshot.md)
and [WPR reference comparison](ada-wpr-handoff.md).

## Checks

AdaWprPlan validates a nonzero 4 KiB-aligned start, exactly 1 MiB, checked
addition, exact agreement with WPR end and containment in the framebuffer.
As a conservative software limit every occupied page must fit in u32.
An exclusive end of 2^44 bytes is representable this way. This arithmetic
test says nothing about the amount of physical VRAM on a laptop.

AdaPreparedMemory retains the region from the same handoff used to
write the metadata. The FWSEC plan borrows the region and ROM. The caller
must still keep a single adapter and boot attempt across these steps.
A validated layout alone cannot prove actual VRAM reservation, firmware
identity, adapter affinity, DMA visibility or quiescence. Generic offline
FWSEC encoders retain their existing input format. Native startup is disabled.

## Evidence

The [reports](../reports/ada-v0.22/) cover 140 workspace tests, 384 public
geometry and metadata comparisons, 256 Linux metadata comparisons and a
Windows-target compile-only probe with 26 exports. The probe includes the
retained region, FWSEC planning and image generation. Its largest detected
frame is 632 bytes. The probe was never run as a driver.

Run python3 tools/check_ada_preparation.py and python3 tools/check_firmware_boundary.py.
The native memory mock compares the serialized offset, size and end at
0x98, 0xa0 and 0xa8 to the encoded FRTS page fields. Four invalid sizes
each unwind nine objects. A separate ROM test shifts the memory limit and
top reservation and checks the resulting command. The compiler rejects
closing the preparation owner before the plan's last use. Seven preparation
lifetime checks and the ROM owner rejection passed. No device was accessed.
