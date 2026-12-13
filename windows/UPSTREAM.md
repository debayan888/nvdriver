# Source provenance

This Windows companion is adapted from the MIT-licensed project
[nvdriver/nvdriver-windows](https://github.com/nvdriver/nvdriver-windows), base
commit `859a5fbadcbfa6f08ed01ec3811b67622f43e165`.

The Linux reference is [debayan888/nvdriver](https://github.com/debayan888/nvdriver),
commit `5879d3b33b13a10df22b403927027ca7c19111af`. Its existing source is preserved
when this companion is published under `windows/` on a review branch.

Public NVIDIA source comparisons use
[open-gpu-kernel-modules f6913565](https://github.com/NVIDIA/open-gpu-kernel-modules/tree/f6913565e860631c94879f463d0f3e0a7e7da9e2),
version 620.85.02. Attribution and MIT terms are retained in LICENSE and source.
Microsoft WDK/SDK 10.0.26100 and pinned DDI documentation are external references;
individual audits record identities, hashes, scope and intentional differences.

No proprietary NVIDIA firmware/driver binary or Microsoft SDK header is included.
Structurally valid artifacts still require legitimate provisioning, matching
releases and hardware authentication. Historical inherited reports are not
release evidence; current limits are recorded in docs/RTX4050_LAPTOP.md.

The [v0.27 upstream review](analysis/ada-windows-upstream.md) compares
nvdriver-windows release 573f9b7178c2337667063d616e8d7f9f80f139de and
update 58505a8ac4ff8d53dcb43f02d71f3e196fa8c869. Device lock scope and
command header work draw on that update. No release binaries are bundled.
