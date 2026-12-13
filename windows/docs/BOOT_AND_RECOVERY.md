# Boot-candidate acceptance and recovery plan

There is **no installable candidate yet**. Current source returns unsupported for
Ada live initialization. A successful compile, source ZIP or EXE wrapper does not
make a bootable driver. The first test candidate will be identified explicitly;
it must include a versioned native SYS/INF/catalog package, checksums, exact test
logs, known limitations, installation steps and a tested recovery procedure.
No installer or automatic rollback is supplied before these requirements pass.

## Acceptance before handing over a candidate

First validate the complete offline gate and all touched boundary/oracle checks.
Then use a disposable Windows VM with isolated GPU passthrough and WinDbg, record
the stock-driver baseline, and test the actual native load/start/stop/remove,
firmware authentication/initialization and recovery paths. Preserve dump/logs on
any failure and fix the algorithm before another attempt. Never treat a synthetic
ready flag as firmware readiness.

Label evidence separately: driver-loadable, Ada-initialized, display-verified,
CUDA-verified and performance-measured. A laptop desktop running on its integrated
GPU is not proof that the experimental NVIDIA driver works. Bare-metal laptop
installation requires target OEM/VBIOS, subsystem IDs, MUX/panel routing and
power/recovery evidence after isolated tests. Native Windows boot tests remain
unrun in this workspace.

Electrical/thermal acceptance requires stock VBIOS and voltage, power and thermal
protections, with no clock/voltage/power-limit overrides. The restricted Falcon
adapter does not expose those register paths. This alone cannot guarantee board
safety: firmware, sequencing, cooling and platform behavior still need measured
validation. Capture idle/load power, temperature, clocks and error behavior under
stock and candidate drivers, including stop/start and suspend/resume.

Display acceptance includes EDID/modes, RGB/full-range handling, black/white and
gray ramps, channel patterns, gamma/ICC behavior, supported bit depths and HDR
transitions, brightness, panel/MUX/external outputs and recovery after resume.
Physical measurement is required where visual inspection is insufficient. None
of these color/display checks has passed for this implementation yet.

Performance claims require the same machine, workload/output validation, OS,
firmware, power policy and thermal conditions, with repeated timing/bandwidth
measurements. Driver overhead can be optimized; physical bus width, lanes, memory
channels, fused resources and OEM power budgets cannot be promised unlocked.

## Recovery requirements

An instant switch back cannot be guaranteed after a kernel/boot failure or GPU
hang. A software uninstaller cannot run when Windows cannot boot. A VM snapshot
reduces OS recovery cost but does not guarantee recovery of a physically hung
GPU. Do not promise a card can be recovered without a power cycle.

Before any future laptop candidate, retain the stock OEM/NVIDIA installer and
export the relevant DriverStore packages, including the integrated/display
adapter as appropriate. Record exact stock and candidate published INF names,
provider/version, hardware IDs and checksums in an installation manifest. Do not
delete the stock packages or use a clean-install option that removes recovery
state. Keep backups on externally accessible storage.

Prepare and verify access to Safe Mode and Windows Recovery/recovery media before
changing the driver. Keep the BitLocker recovery key privately available when
applicable; never put it in logs or GitHub. Drive letters and package names in
Recovery must be discovered and checked, never guessed.

The actual candidate handoff must test two recovery routes: restore the known
stock package from a booted test environment, and remove only the manifest's
experimental package from offline Windows/WinRE and restore the stock package.
The commands must name the exact recorded package and verify identity before
removal. No generic delete-all-driver, forced reboot, security bypass or untested
one-click rollback script is part of this checkpoint. All candidate installation
and rollback paths remain unrun.
