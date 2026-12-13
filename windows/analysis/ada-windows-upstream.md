# Windows upstream review and Ada integration · v0.27

## Release decision

**Keep the NVIDIA/OEM driver installed.** The upstream v0.2.0 MSI does
not match either known RTX 4050 Laptop device ID. The newer live firmware
path also rejects Ada. Editing an INF would invalidate its catalog and
would leave that architecture check and the missing Ada boot path unresolved.

| Source inspected | Finding |
|---|---|
| [Upstream v0.2.0](https://github.com/nvdriver/nvdriver-windows/releases/tag/v0.2.0) | Alpha MSI, embedded INF version 20.0.16.2171. The INF and PowerShell payloads exactly match tag commit 573f9b7178c2337667063d616e8d7f9f80f139de |
| [Reviewed update](https://github.com/nvdriver/nvdriver-windows/commit/58505a8ac4ff8d53dcb43f02d71f3e196fa8c869) | 43 commits ahead of our historical base. INF version 20.0.16.2175. The packaged MSI predates the poller and device locking changes |
| [Live entry](https://github.com/nvdriver/nvdriver-windows/blob/58505a8ac4ff8d53dcb43f02d71f3e196fa8c869/kernel-wddm/src/gsp_session.rs#L845) | Both revisions require Blackwell2. Upstream reports RTX 5090 results. Those claims have not been reproduced here |
| [Static inspection](../reports/ada-v0.27/upstream-msi.json) | SHA-256 matches the GitHub asset digest. Cabinet contains six files. Fifteen NVIDIA IDs include 2684 (4090) and omit 28A1 and 28E1. No package or custom action was run |

The [WiX source](https://github.com/nvdriver/nvdriver-windows/blob/58505a8ac4ff8d53dcb43f02d71f3e196fa8c869/packaging/msi/nvdriver_wddm.wxs)
passes SkipTestSigningCheck to the bundled script. That switch skips a
script check. Windows still applies its driver signing requirements.
The script imports a test certificate into machine Root and TrustedPublisher,
stages the package with PnPUtil and changes user-mode driver registry paths.
The uninstall action ignores its return status. The script parses English
PnPUtil labels to remove packages by original INF name and rescans. It
does not select and verify the previous OEM package, restore those trust
stores or provide recovery when Windows cannot boot. No installer or
uninstall logic was imported. Keep a future installer gated on actual
isolated recovery evidence and the exact board and package identity.

Reproduce with Python olefile 0.47, libarchive-c 5.3 and system libarchive.
Run `python3 tools/audit_upstream_msi.py PATH_TO_MSI UPSTREAM_CHECKOUT`
with both pinned commits available. This checks a fixed artifact, not a
general INF resolver or signature verification tool. A digest match cannot
attest hardware safety or establish that the binary was built from the tag.

## Applied findings

* Upstream added a device destruction guard. This branch uses the adapter
  state lock for device table creation, failed wrapper allocation cleanup
  and normal destruction. The code borrows the table after acquiring the
  lock. Pool allocation, pool release and argument writes stay outside it.
  WDK 10.0.26100.0 d3dkmddi.h declares both callbacks at PASSIVE_LEVEL.
  The host harness extracts the actual callbacks and exercises all 32 slots,
  table exhaustion and allocation failure with a mock lock. This does not
  establish concurrent kernel correctness. The upstream poller and its
  performance claims are specific to a different execution path.
* Upstream ga10x_gsp.rs write_headers_r620 pointed to the version 2 command
  header. NVIDIA 620.85.02 src/nvidia/src/libraries/msgq/msgq.c lines 80–177
  and msgq_priv.h supply the layout and constructor. The new comparison
  compiles its header construction block and checks all 32 bytes in addition
  to 384 initial RMARGS records. There are 63 command entries. We retain the
  256 KiB command and 512 KiB status sizes from the public silicon defaults
  and use actual ADL pages. Upstream uses equal queue sizes and sequential
  addresses. Firmware owns the status header. No head register was written.

## Ownership and open work

The original ten WDDM buffers now share one lifetime with a LibOS table,
eight log allocations, RMARGS and a 193-page queue mapping. The owner budgets
private pool storage and the rounded capacity of all 21 buffers. It uses
separate page runs for firmware and queues and rejects collisions between
them and other buffers. The optional OOM descriptor is omitted. A paging
policy mismatch or a request for unimplemented secure transport fails before
allocation. These are offline preparations only.

[Tests](../reports/ada-v0.27/ada-preparation-tests.txt) cover all 63 create,
map and ADL failures, two private pool failures, seven last-page alias cases,
an exact budget and one-byte shortfall, ownership through 271 simulated
faults, and the device callback test. [WDK checks](../reports/ada-v0.27/native-layout.json)
cover 380 selected fields. The compile-only probe's largest frame was 888 bytes.

Still required are trusted hardware inputs, adapter generation and teardown
synchronization, coherent publication, queue tracking and register ordering,
RISC-V reset, LibOS mailboxes, Booter Load, peer validation and init RPCs.
Native Ada startup stays disabled. No changes to clocks, voltage, thermal
policy, Windows trust or the laptop were made.
