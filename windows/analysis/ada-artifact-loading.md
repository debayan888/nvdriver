# Native Ada artifact acquisition and CPU preparation

The v0.9 checkpoint adds a native five-artifact file owner and a safe-core bundle
parser. It connects actual file acquisition to the Booter/RISC-V/payload/WPR
preparation APIs. It does not connect them to StartDevice, execute firmware or
establish Windows/GPU support.

## Source and OS contracts

Roles follow the MIT Linux `src/nvidia/kernel/ga10x_gsp.rs` and `gpu/gsp_ucode.rs`
at `5879d3b33b13a10df22b403927027ca7c19111af`: GSP, Booter Load/Unload,
wrapped RISC-V bootloader and Ada scrubber. Linux uses the HS Booter parser for
the scrubber too. NVIDIA's public source at
`f6913565e860631c94879f463d0f3e0a7e7da9e2` independently provides production
`ksec2GetBinArchiveSecurescrubUcode_AD10X` resources. References remain external.

Existing WDK contracts for IoGetDriverDirectory, ZwCreateFile,
ZwQueryInformationFile and ZwReadFile apply. Counted UNICODE_STRING names are
relative to the retained miniport image-directory handle. Calls require a system
thread at PASSIVE_LEVEL with special kernel APCs enabled; unload must wait for
active file operations. No new NT imports or DDI declarations were introduced.

## Implemented behavior

`FirmwareName` accepts 1–128 UTF-16 units restricted to ASCII alphanumeric,
underscore, hyphen and dot, with alphanumeric first/last characters. No trailing
NUL is included. Paths, streams, separators, trailing-dot/space aliases and
non-ASCII names are outside this deliberately small basename contract. Callers
supply all five names; no release suffix, fallback folder or other installed
driver package is guessed or searched.

`load_ada_firmware` rejects case-folded name aliases before file I/O and reads
sequentially under a **shared 128 MiB budget**. Each queried size must fit the
remaining budget before pool allocation. Exact-read checks remain mandatory.
Errors preserve the failing role and NTSTATUS; partial acquisition drops the
prefix. The cached directory belongs to DriverEntry/unload. CPU file buffers
survive file/directory closure until their own owner drops, independently of any
future DMA allocation.

`AdaFirmwareBuffers::signature_registers` derives each register offset from its
descriptor without MMIO. The platform owner must validate/read the actual values
and propagate failures, without substituting zero. `plan` takes explicit per-role
fuse values and a signature mode, then borrows the owned bytes into
`AdaArtifactPlan`. Malformed roles, unsupported modes and missing signatures
report the role/cause without changing the source.

The composed plan exposes existing Booter, RISC-V, GSP payload and WPR handoff
preparation. Borrows cannot outlive the file owner. No method sets ready/verified
state, allocates DMA, programs registers or executes firmware on Drop. Device
VBIOS/FWSEC acquisition is separate from this file bundle.

Unique basenames do not prove distinct underlying files or correct semantic
roles: the HS format does not distinguish every Load/Unload/scrubber artifact.
Matching release/OEM provenance and role associations remain the provisioner's
obligation. Structural parsing is not cryptographic authentication. This change
does not implement an installer or trusted artifact manifest/catalog policy.

## Offline evidence

Five new core integration tests cover composed handoff, descriptor-derived
registers, malformed roles, missing signatures without fallback, unsupported mode
and wrong containers. **92 workspace tests (44 unit, 48 integration)** pass,
alongside formatting and Clippy with warnings denied.

The actual native reader/bundle owner and extracted lifecycle bodies pass
**13 host tests**, using mocked NT files/pool/directory operations:

- All five buffers survive file/directory closure; final Drop frees each once
  with tail canaries intact. Path and case-folded role aliases cause no file I/O.
- All five acquisition positions fail at open, allocation and read: **15 failure
  paths**, with exact role/status, prefix cleanup and successful retry.
- A file larger than the remaining aggregate budget fails before its allocation.
- Parser/fuse failures retain CPU ownership until Drop or successful revalidation.

Two negative checks remove the exact-read and aggregate-budget guards in
temporary copies. Each intended runtime test fails; compile errors/unrelated
failures are not accepted. Host allocations above 64 KiB simulate resource
failure, so a regressed budget check cannot exhaust host memory.

The external-artifact checker additionally accepts the public production Ada
scrubber: **7,424 image bytes**, 768 signature bytes, 8,312 wrapper bytes.
Prepared bytes and signature-selection errors match Linux. Vendor bytes are
decoded only externally and deleted after comparison; reports retain hashes and
sizes. Existing 29,312 parser comparisons, 1,296 synthetic signature selections
and 873 synthetic image comparisons still pass. No vendor firmware is bundled.

```sh
cargo test --locked -p nv-win-core --test ada_artifact_bundle
python3 tools/check_firmware_boundary.py
python3 tools/check_boot_artifacts.py \
  --linux-root /workspace/nvdriver \
  --open-gpu-root /workspace/nvdriver-reference/ogkm \
  --nouveau-headers /workspace/nvdriver-reference/nouveau
```

The unsigned Windows cross-build passes PE hygiene: 74,752 bytes, 30 kernel
imports, largest detected stack frame 920 bytes, no forbidden SIMD instructions.
SHA-256: `5dd12eb865a00777353d8727573fb09934677a86d547fe0c9e0fb17f5956c482`.
New entry points are outside native startup; the resident-image audit does not
establish their runtime stack/IRQL or future DMA behavior. Source-hashed results
are retained in `target/wdk-validation/` and included in the source bundle.

## Remaining release work

Ada still fails before hardware boot. Artifact provisioning/compatibility,
actual VBIOS/platform/fuse reads, system-thread execution, DMA remapping,
FWSEC/SEC2/scrubber execution and quiescence, WPR programming and GMCAPI startup
remain required. Graphics/CUDA, laptop power/display/recovery, native WDK
validation/signing and isolated Windows hardware tests are unrun. This is
development source and CPU evidence, not an installable Windows driver.
