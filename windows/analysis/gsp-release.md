# Ada GSP container release checks

The native firmware owner and AdaArtifactPlan now require an expected release
from the caller. The current code does not choose a production version. Neither
the marketing driver version nor the supplied ELF itself is an independent
source for that decision. The test value 620.85.02 belongs to generated fixtures.

The strict path checks the full raw .fwversion section against the expected bytes
and a single terminal NUL. It rejects an empty policy, embedded NUL in the policy,
missing or extra termination, nonmatching text, invalid section name indices,
and duplicate .fwimage, .fwversion or selected .fwsignature_ad10x entries.
The generic inspection parser keeps its previous last-match and trimming behavior.
Code preparing an Ada bundle must use the strict path. No production release
can be inferred from this check alone.

## Reference comparison

The oracle compiles _kgspFwContainerGetSection and _kgspFwContainerVerifyVersion
from NVIDIA OGKM kernel_gsp.c at f6913565e860631c94879f463d0f3e0a7e7da9e2,
using the public Libos ELF declarations and version section name. Host string
and checked arithmetic functions stand in for the portability layer. The
subsequent caller's terminal NUL test is applied separately. It matters because
the verification helper compares the expected prefix and total size and uses
its termination sanity flag only for diagnostics.

A generated set of 2,625 distinct version byte sequences includes every
single-byte substitution, truncated prefixes and zero padding. The Rust and
public decisions agree throughout this set. Three extra inputs duplicate the
selected image, version or signature. Public reverse lookup accepts these inputs.
The new Ada policy rejects all three so an earlier entry cannot be shadowed.
All containers fed to the C reference have bounded extents. Invalid indices
are tested separately in Rust. This comparison covers metadata only.

Run from windows with a host C compiler and external reference checkout.

```sh
python3 tools/check_gsp_release.py --open-gpu-root /path/to/ogkm
cargo test --locked -p nv-win-core --test ada_artifact_bundle
python3 tools/check_firmware_boundary.py
```

The host owner rejected a different expected release, kept all five allocations
available for a successful retry, and freed all five once. The retained-method
Windows probe includes strict ELF parsing among its 25 exports. It passed at
30,208 bytes with a 616-byte largest detected frame. The separate resident
cross-build remains 76,288 bytes with a 920-byte largest detected frame.
See [the reports](../reports/ada-v0.18/).

## Remaining obligations

A matching string cannot authenticate an image or establish protocol compatibility.
A trusted release source and independent verification of all component identities,
signatures, OEM VBIOS and fuse inputs are still required. Ada native startup
remains disabled. Nothing here is a firmware execution or GPU boot result.

## 0.18.1 role binding

The pinned AD102 Booter Load and Unload metadata both specify engine mask 1
and microcode ID 3. The AD10X secure scrubber metadata specifies mask 1 and
ID 13. The earlier synthetic scrubber reused Booter ID 3, so its tests could
not distinguish the two register selections. The corrected fixture and
external wrappers now exercise both. The public GA100 dev_fuse.h constants
agree with the existing SEC2 register calculation at 0x824148 and 0x824170.

The Ada bundle rejects a wrong mask or role ID before returning signature
register addresses and independently during plan construction. The native
preparation test verifies that a wrong engine now fails before allocation.
The separate invalid signature placement case still releases all nine objects.
The check is limited to this observed profile. It cannot differentiate Load
and Unload or prove either file belongs to a trusted package. No fuse register
was read or written. See [the updated evidence](../reports/ada-v0.18.1/).
