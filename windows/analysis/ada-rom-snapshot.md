# RTX 4050 Laptop expansion ROM and FWSEC

The production approval table is empty. No physical ROM read has occurred.
This change extends the [board selection helper](ada-board-policy.md).
StartDevice remains disconnected from it.

## Source contracts and assumptions

[DxgkCbReadDeviceSpace](https://learn.microsoft.com/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_read_device_space)
can read expansion ROM bytes at PASSIVE_LEVEL. WDK 26100 dispmprt.h
maps DXGK_WHICHSPACE_ROM to wdm.h PCI_WHICHSPACE_ROM (0x52696350).
The layout check compiles the selector against those headers.

NVIDIA open modules at f6913565e860631c94879f463d0f3e0a7e7da9e2
route AD107 through kvbiosGetBaseBiosMaxSize_ed6b8b in generated
g_kern_vbios_nvoc.c and .h. Its 1 MiB limit bounds this reader. In
kern_vbios_tu102.c, kvbiosExtractVbiosFromRom_TU102 can locate a PCI
header away from PROM offset zero, locate expansion images, bound the
size and copy the data. kern_vbios.c parses FWSEC from that snapshot.

Windows might expose a different byte range or no ROM on a hybrid laptop.
Our intentionally narrow policy requires an independently verified
Windows ROM view beginning at offset zero with an exact length in 512-byte
units and SHA-256 for that view. It accepts no offset search, partial data,
alternate transport or inferred size. There is no direct PROM or EEPROM
access. A digest match alone cannot establish a trusted origin.

## Implementation

The same adapter handle and callback supply the PCI header and ROM. The
helper requires a unique board record and all five file matches before
allocating one nonpaged ROM buffer. It checks status, byte count and
digest before parsing. The Ada path selects FWSEC V3, requires the GSP-only
engine mask 0x400 and validates the descriptor-derived fuse register.
This is a conservative profile pending OEM evidence. No fuse is read.
LaptopFirmware owns the snapshot and borrows the five files. An FWSEC
plan borrows the snapshot. Device teardown must remain serialized by the
future caller. No command is submitted.

## Reproduction and evidence

Run python3 tools/check_firmware_boundary.py from windows. The harness
uses generated records from src/nvidia/tests/fwsec_preparation.rs. The
positive case overwrites the simulated ROM after the single read, then
prepares the expected FRTS bytes from the retained snapshot. Failure cases
cover invalid pins and lengths, allocation failure, callback errors,
wrong counts, hash errors, changes outside the parsed region, malformed
descriptors, engine mismatch and retry. All ten ROM allocations in the
retry test were released. The test harness verifies five deliberate guard
regressions and requires compiler error E0515 for a plan escaping its owner.
See [offline results](../reports/ada-v0.21/).

The helper may be removed by dead-code elimination in the resident image.
The mock does not establish Windows ROM availability, real firmware
authenticity, device-specific power behavior or successful startup. Obtain
independent OEM evidence and test under an isolated Windows debugger before
considering any approved record. Keep the native path disabled meanwhile.
