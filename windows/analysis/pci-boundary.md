# PCI resource and MMIO boundary validation

Evidence **[A][V]**: actual kernel Rust source compiled and executed against
ordinary host RAM, with NT mapping functions replaced by mocks. No physical GPU,
device file, Windows kernel or firmware was accessed.

## Reference and implementation

The complete Microsoft WDK/SDK 10.0.26100 header probe now checks **363 layout and
constant facts**, including **62 NT facts** for Unicode/object/status/file/event
types, driver/device/IRP/I/O-stack prefixes and the packed PnP resource chain.
Those 62 comparisons found no differences; existing NT declarations were retained.
In particular `POINTER_ALIGNMENT` in the WDK explains the eight-byte spacing of
the DeviceIoControl parameters. Replacing those offsets with packed u32 fields
would be incorrect on Windows x64.

`CM_PARTIAL_RESOURCE_DESCRIPTOR` is 20 bytes with four-byte packing. Its memory
start/length and the enclosing list offsets match the existing Rust declarations.
The public WDK constants and Memory40/48/64 members establish the existing length
scaling of 8/16/32 bits. This is resource decoding, not a register-programming
sequence or proof of correct firmware initialization.

The native `MappedBar0` accessor previously checked the available byte range but
accepted unaligned offsets. A Rust volatile u32 operation requires an aligned
pointer even on processors that tolerate some unaligned machine accesses.
The mapping path now rejects physical bases not aligned to four bytes; read/write
paths reject unaligned offsets before pointer arithmetic or dereference. Invalid
reads return the existing u32::MAX sentinel and invalid writes have no effect.

## Tests against the actual boundary

`tools/check_pci_boundary.py` extracts the actual Rust NT declarations, preserving
their representation attributes, and imports **the existing kernel pci.rs** into
a temporary host test crate. It replaces only the NT mapping functions. The
driver's parser, map/unmap and volatile accessor implementations are exercised
directly, rather than reimplemented in a mock.

Three tests pass:

1. A 4 KiB host allocation with guard words exercises every aligned register
   position, every unaligned byte offset, end-of-window/cross-boundary offsets,
   near-u32::MAX offsets, unmapped reads/writes and idempotent unmap. Invalid
   writes preserve the complete snapshot and both guard words.
2. Invalid mapping geometry fails before calling the mock OS. Null mapping
   failures propagate; noncached/readwrite flags and the 16 MiB cap are verified.
3. Synthetic translated resources exercise nonmemory skipping, the actual packed
   descriptor stride, three returned memory resources, all three large-memory
   scaling encodings, empty partial lists and null input.

A fourth **negative regression check** temporarily removes only the physical-base
alignment guard from a copy outside the checkout. The geometry test must fail
at runtime. It never runs unaligned volatile operations against the old code.
An unrelated compilation error is not accepted as a successful negative test.

Run:

```sh
python3 tools/check_pci_boundary.py
```

The source-hashed JSON is written to `target/pci-boundary/result.json`. Current
copies of the log and JSON are retained in `target/wdk-validation/`. The Windows
cross-build and PE audit also pass after the guard change. Image SHA-256:
`5db24ed90529681949b1705085f0c269f093abdc412be46b9adedd0f91af2124`.

## Limits

The harness executes the host-memory boundary, not the real MmMapIoSpaceEx API.
It does not establish cache coherency, DMA ordering, ISR/DPC concurrency, correct
register values, PnP ownership or live device recovery. The native resource parser
still consumes only the first full descriptor list and treats the first three
memory resources as apertures; actual PCI BAR correspondence requires platform
evidence. Its pointer validity is a trusted OS contract, not a parser for hostile
user-supplied resource pointers. Direct mapping versus WDK callback ownership and
mapping failure/teardown paths still require a wider native review. These tests
do not make the unsigned image installable or the Ada boot path functional.
