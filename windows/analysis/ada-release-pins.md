# Ada firmware identity checks

The two Booters have identical SEC2 role metadata. The file reader now
requires a separate SHA-256 digest per role. AdaFirmwareBuffers keeps its
five buffers private. Its match_release method checks the complete in-memory
files before returning PinnedFirmware. Register selection and planning use
the same borrowed bytes, so replacing files on disk cannot change the plan.
The expected GSP version travels with the pins. Empty or NUL-containing
versions, zero digests and duplicate digests fail before hashing.
A provider failure preserves the role and NT status. A mismatch preserves
the role. The caller can retry or drop the owner without opening new files.

## Windows boundary

See [BCryptHash](https://learn.microsoft.com/windows/win32/api/bcrypt/nf-bcrypt-bcrypthash)
and [CNG pseudo-handles](https://learn.microsoft.com/windows/win32/seccng/cng-algorithm-pseudo-handles).
The Windows 26100 shared bcrypt.h declares a seven-argument WINAPI routine
with ULONG lengths and defines BCRYPT_SHA256_ALG_HANDLE as 0x41. The x64 WDK
km/cng.lib contains BCryptHash for cng.sys. Use PASSIVE_LEVEL, no secret,
the checked whole-file length and a 32-byte output. The generated import
library fallback is for offline linking only. Windows host tests call bcrypt
in user mode. Linux tests use libcrypto SHA256 and require libcrypto.so.
The unused kernel path can be discarded during linking. A resident PE pass
does not demonstrate kernel CNG execution.

## Verification and limits

Run python3 tools/check_firmware_boundary.py from windows. The harness checks
the standard abc digest, changes the final byte of each fixture, swaps Booter
filenames, rejects ambiguous policies and retries after closing the directory.
A temporary mutation omits the comparison and must fail the rejection test.
All 30 allocations from the six substitution cases were freed.
See [offline results](../reports/ada-v0.19/).

Fixture pins are generated from separate synthetic originals. The original v0.19 API allowed caller-selected pins.
[v0.20](ada-board-policy.md) restricts that API to tests. No production pins or trusted release source
are present. The safe core parser also remains available for offline analysis.
Before native startup, establish signed package membership, approved device
and version policy, rollback protection and NVIDIA signature verification.
Bind policy to the actual laptop and platform inputs. Exercise provider
failures and kernel behavior in an isolated Windows lab. Native Ada startup
remains unsupported.
