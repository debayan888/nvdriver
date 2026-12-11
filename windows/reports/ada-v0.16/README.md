# 0.16 offline evidence

These logs/reports cover Linux-host unit tests, actual-module NT/Dxgkrnl mocks,
compiled public-source comparisons and Windows-target compile/disassembly checks.
They do not record Windows kernel, firmware or physical GPU execution. No driver,
firmware or SDK binary/header is included. Original external reference hashes and
source hashes remain in each report; local absolute paths identify the run inputs.

Current totals: 120 workspace tests and 44 native-boundary host tests; six offline
gates and seven PE gate self-tests pass. The HS-specific evidence adds 432 complete
reference traces (304 timeout cases), 21 constant checks, two negative regressions,
42 boundary fault cutpoints across ten core tests, and four compiler lifetime
rejections with valid counterparts. Three external HS production records pass
SEC2 profile and loaded-signature geometry checks without firmware execution.

`rust-tests.txt`, the gate/build/PE reports, preparation and HS reports, boot artifact
and WPR comparisons, and the 21-export retained-method probe reflect this pass.
Unchanged boundary/ABI/public-reference results from 0.15 are reused only where
their source hashes still match. Historical 0.15 evidence is retained separately.
The source packager checks report hashes against current payload source before
creating an archive. Logs copied as `.txt` have trailing whitespace normalized;
JSON and source hashes are not rewritten.

Resident PE: 76,288 bytes, 30 NT imports, maximum detected frame 920 bytes.
Deleted compile-only probe: 24,064 bytes, 21 retained exports, two NT/two HAL
imports, maximum detected frame 616 bytes. Both pass instruction/import hygiene;
neither was executed. These checks do not bound call depth or establish IRQL,
coherency, authentication, display, thermal or recovery correctness.

See [the HS implementation audit](../../analysis/falcon-hs.md),
[current status](../../HANDOFF.md) and [candidate/recovery criteria](../../docs/BOOT_AND_RECOVERY.md).
Windows-host CI evidence is recorded separately in `reports/windows-host-ci/`.
No bootable/installable RTX 4050 Laptop candidate exists.
