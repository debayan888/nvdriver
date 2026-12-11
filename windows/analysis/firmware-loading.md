# Firmware file ownership and image-directory lookup

Evidence **[A][V]** only. Windows file APIs and physical GPU startup remain unrun.
This describes the v0.6 single-file/lifecycle checkpoint. Subsequent shared-budget
Ada acquisition and current results are in [the bundle audit](ada-artifact-loading.md).

## Implemented behavior

The loader previously hardcoded `\SystemRoot\System32\drivers\gsp_*.bin` while
calling it DriverStore loading. It now acquires Microsoft's **DriverDirectoryImage**
handle for this miniport during DriverEntry and opens the selected filename
relative to that directory. The INF's run-from-store image location can therefore
determine the directory without guessing a hashed DriverStore folder name.
This does **not** search another NVIDIA package or provision firmware files.

DriverEntry releases the owned directory handle if subsequent miniport
initialization fails. The unload callback retires it after users are quiescent.
File loads borrow the root handle and own a separate synchronous file handle;
the returned nonpaged buffer remains independently owned until its Drop.

The reader now rejects short/zero/oversized read counts instead of accepting
`min(bytes_read, file_size)`. It validates both returned and completion statuses,
file size/type and the meaningful extent of FILE_STANDARD_INFORMATION. Its
128 MiB cap fits the u32 read length. Output state is reset before query/read.
RAII closes acquired file handles and frees failed-read buffers on error paths.
No file write, security/boot change, firmware execution or GPU operation is added.

## Source contract

External, pinned Microsoft DDI documentation at
`MicrosoftDocs/windows-driver-docs-ddi` commit
`7515063cea4c9e98db6a92986c5b4ddb0463fd16` was read for ZwCreateFile,
ZwQueryInformationFile, ZwReadFile, IoGetDriverDirectory and DRIVER_DIRECTORY_TYPE.
The complete WDK/SDK 10.0.26100 headers also confirm the declaration. Key contracts:

- DriverDirectoryImage is enum value **0**, not a string/path-returning API.
  IoGetDriverDirectory returns an owned directory **handle** that must be closed.
- IoGetDriverDirectory requires PASSIVE_LEVEL in a system thread and is available
  since Windows 10 1803. DriverEntry runs in a system thread at PASSIVE_LEVEL,
  as Microsoft's [DriverEntry guide](https://github.com/MicrosoftDocs/windows-driver-docs/blob/staging/windows-driver-docs-pr/kernel/writing-a-driverentry-routine.md)
  specifies. The cached root remains subject to the documented caller/lifecycle
  requirements; host tests do not establish Windows execution context.
- Zw file operations require PASSIVE_LEVEL with special kernel APCs enabled.
  FILE_SYNCHRONOUS_IO_NONALERT makes ZwReadFile wait for completion. A second wait
  on that synchronous handle would violate the documented contract.
- IO_STATUS_BLOCK.Information is the number of bytes actually read. The full
  queried file must be read before the buffer is returned to firmware parsers.

No SDK declarations or vendor firmware were copied into this checkout. References
are retained under `/workspace/nvdriver-reference/wdk/` and external package trees.

## Tests and build

`python3 tools/check_firmware_boundary.py` executes the actual firmware.rs and
extracts the actual DriverEntry/unload bodies. NT file/pool/directory functions,
miniport registration and admin destruction are mocked. Eight tests pass:

1. Complete file copies and returned-buffer lifetime after file close; meaningful
   22-byte query metadata and full 24-byte metadata both work.
2. Open, completion-status, null-handle, query and pool-allocation failure cleanup.
3. Empty/negative/oversized file sizes, directory metadata and incomplete or
   oversized query metadata rejected before pool allocation.
4. Short/zero/overreported reads and failed read/completion statuses rejected;
   buffers and acquired file handles are released.
5. Ada/Turing relative filenames under the acquired image-directory handle,
   independent buffer ownership and idempotent directory retirement.
6. Unsupported architectures, missing initialization and directory API failures.
7. File-open retry without losing the cached root; duplicate initialization fails.
8. Directory-init failure avoids miniport registration; registration failure and
   unload close the acquired directory handle on their respective paths.

One negative regression check disables the exact-read guard in a temporary copy.
The specific short-read test must fail at runtime; compile errors do not count.
Source-hashed JSON/logs are retained in `target/wdk-validation/`.

The compiler oracle now checks **366 selected WDK facts**, including the new enum
value, enum width and API signature, plus 60 callback ABI shapes. Existing PCI,
DMA and session suites pass again with the updated NT declarations: **19 host
boundary tests total**, alongside 76 workspace tests at this v0.6 checkpoint. These are CPU tests, not
Windows file-system, IRQL, Driver Verifier or hardware tests.

Windows AMD64 cross-build/PE audit: 74,752 bytes, 30 ntoskrnl imports, largest
detected stack frame 920 bytes and zero forbidden SIMD instructions. Unsigned
image SHA-256:
`2074cd5741d911e99c15a38ebe3d04b05f1605eb2aca1723f867e451189952d7`.
This image digest is the v0.6 checkpoint; the subsequent core-only Ada artifact
preparation checkpoint and current image digest are recorded in
[the current RTX 4050 status](../docs/RTX4050_LAPTOP.md).

## Remaining release work

The current INF stages only the miniport. Matching authorized signed GSP/FMC/
booter artifacts still require a verified provisioning path and compatibility
checks. The new lookup does not solve that dependency. The single-artifact GSP
versus FMC class mismatch, missing Ada boot path, payload handoff, current GMCAPI
initialization, native graphics/CUDA providers and live DMA quiescence remain
unresolved. See [the boot audit](gsp-payload-and-dma.md).

The tested lifecycle bodies use a stub for miniport registration; full Windows
DriverEntry/PnP execution is not established. Native `validate_all.ps1`, catalog/
signing, isolated Windows bring-up and RTX 4050 Laptop validation remain required.
This checkpoint is not an installable or working GPU release.
