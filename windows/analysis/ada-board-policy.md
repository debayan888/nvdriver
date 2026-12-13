# RTX 4050 Laptop board selection

The v0.20 five-file owner removes caller-selected pins from its production
entry point. The driver would have to carry an independently reviewed
board-to-release table protected by its signed package. APPROVED is empty.
No OEM combination is approved. The only successful records in the tests
are synthetic. There is no call from StartDevice.

## Windows contract

[DxgkCbReadDeviceSpace](https://learn.microsoft.com/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkcb_read_device_space)
takes a live adapter handle, address space, output buffer, offset, length
and output count. WDK 26100 dispmprt.h specifies PASSIVE_LEVEL. The typed
callback sits at offset 0x40 of the x64 DXGKRNL_INTERFACE. The helper uses
the handle from the same captured prefix, checks its size and supported
version, and requests only DXGK_WHICHSPACE_CONFIG at offset zero.
It requires STATUS_SUCCESS and exactly 64 bytes. The v0.20 reader accesses only configuration space.
[v0.21](ada-rom-snapshot.md) adds a separate conditional expansion ROM read.
The future caller must serialize against power transitions and removal.

wdm.h defines PCI_COMMON_HEADER. Check type zero after masking bit 7.
The existing admission table checks NVIDIA vendor 10DE and display class
03 with VGA or 3D subclass. Restrict this policy to the [two verified
4050 Laptop IDs](../docs/RTX4050_LAPTOP.md). Match device, revision,
subclass, subsystem vendor and subsystem device exactly. Conservatively
exclude zero and all-ones subsystem fields until OEM evidence supports
them. Reject both missing and duplicate records before hashing.

## Tests and limits

[Offline results](../reports/ada-v0.20/) include 379 field and constant
checks and 61 callback ABI shapes against compiled WDK headers. The layout
tool checks explicit PCI expectations. The host tests separately check the
Rust decoder with synthetic bytes. Run python3 tools/check_firmware_boundary.py
for the 22 firmware tests, including the extracted interface implementation.
The harness covers eight valid header combinations, wrong IDs and classes,
unsupported header types, 66 incorrect counts, callback failures, empty and
ambiguous policies, and one-field changes to board identity. Injecting two
provider errors at each of five positions stops hashing at the failing file.
The same owner can retry and release all five allocations exactly once.

These are host mocks. No physical PCI read or kernel crypto call occurred.
PCI metadata alone cannot authenticate an OEM board or VBIOS. Before adding
an entry, verify package provenance, exact payload identities, VBIOS and
platform compatibility, signature chain and rollback policy. Bind the
result to one adapter lifetime before native integration. The current design
does not establish those properties or support live device initialization.
