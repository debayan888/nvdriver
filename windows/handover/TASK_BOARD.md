# Shared task board — NVIDIA Windows Ada

Snapshot: 2026-12-13, Asia/Calcutta. Outgoing owner: Codex; next owner: Astra/user.
Astra resumed implementation on 2026-12-13. Update status, owner and evidence when
claiming work. **No bootable driver or device-test installer is ready.**

Statuses: DONE = scope-specific evidence exists; WIP = local/incomplete;
TODO = not implemented/verified; EXTERNAL = needs a real platform/device or
external process. DONE never implies hardware success unless explicitly stated.

## Completed handover baseline

| ID | Status | Deliverable / evidence |
|---|---|---|
| D01 | DONE | Windows companion preserved under `windows/`; Linux original retained; draft PR #1, no merge |
| D02 | DONE | v0.16 firmware/memory preparation, bounded DMA/reset/HS core, restricted native transport and leases; see engineering map |
| D03 | DONE | Published 120 workspace + 44 native host tests, six offline gates, selected WDK/oracle proofs and PE gates |
| D04 | DONE | Windows-host CI at `a37e6c68` and `bfa4ac3b`; no kernel/GPU execution |
| D05 | DONE | Immutable v0.16 source/evidence archive with checksum; no installable binaries |
| D06 | DONE | Handover docs, conversation context, WIP preservation, task/message board and start prompt |

## Ordered continuation queue

| ID | Priority / status | Task | Dependencies | Acceptance evidence |
|---|---|---|---|---|
| T01 | P0 DONE | Verify checkout/base/WIP hashes and read AGENTS + handover; claim the next task in message board | D06 | Exact HEAD/status, patch already-present decision, source hashes and evidence categories recorded |
| T02 | P0 DONE | Review `ada_hs_role.rs` and 12 tests; independently verify scrubber/Load/Unload semantics | T01 | Full public-helper/callee audit; no guessed fields/statuses; review public adapter SEC2 invariant and stale caller-state risks |
| T03 | P0 DONE | Build compiled public-C role oracle outside repo | T02 | Skip/missing-image/reset/error/mailbox/GC6/address/WPR branches; compiled constants; negative probes; explicit strict-reset/poison/provider differences |
| T04 | P0 DONE | Retain new role/adapter methods in Windows compile-only PE and run full gate | T03 | Required exports survive; imports/instructions/frame limits pass; workspace/kernel fmt+Clippy+tests; source-hashed reports. Published gate does not cover local WIP |
| T05 | P0 DONE | Promote role checkpoint only after validation, docs and Windows-host CI | T04 | Coherent changelog/README/evidence/source bundle; CI on exact code head; no false readiness claims |
| T06 | P0 WIP | Design and verify coherent DMA publication, exclusive ownership and quiescent error teardown | T02 | Platform/WDK contracts, every partial-DMA/CPU failure, remove/reset cancellation and backing lifetime proved/tested; no freeing active backing |
| T07 | P0 WIP | Implement authenticated artifact/release selection and OEM VBIOS/fuse/platform acquisition | T01 | Real inputs and signed artifact compatibility, bounds/provenance, no embedded firmware/guessed filenames/fuses |
| T08 | P0 WIP | Implement verified FWSEC/FRTS and ordered scrubber/Booter orchestration | T05 T06 T07 | Exact surrounding call graph and role-specific outcomes; native permissions remain constrained until justified |
| T09 | P0 WIP | Complete GSP RISC-V bootstrap, status queues/RPC and actual ready/error protocol | T08 | No synthetic ready flags; firmware version/protocol checks, bounded waits and failure cleanup |
| T10 | P0 TODO | Complete supported WDDM caps/segments/allocation/paging/MMU and IOMMU lifecycle | T06 T09 | Replace incomplete model responses/legacy fallback assumptions; exact DDI contracts, ownership and failure tests |
| T11 | P0 TODO | Complete scheduling, fences, interrupts/DPC, TDR and stop/remove/reset/power behavior | T10 | Exact native contracts; bounded recovery and teardown; no placeholder success paths |
| T12 | P0 TODO | Implement graphics/display + panel/MUX/EDID/output handling and user-mode integration | T10 T11 | Real rendering/presentation and mode handling; iGPU-only desktop not counted as NVIDIA success |
| T13 | P1 TODO | Complete CUDA/compute user-mode/RM/protocol compatibility | T09 T10 T11 | Correct copies/kernel outputs and error/lifecycle cases; no mock capability/telemetry accepted |
| T14 | P0 EXTERNAL | Acquire exact target metadata and stock baseline, isolated GPU Windows environment + debugger | T01 | OEM/model/subsystem/VBIOS/OS/stock package, device isolation, logs/dumps and independent recovery path |
| T15 | P0 TODO/EXTERNAL | Native WDK INF/catalog/package/signing validation | T05 T09 T10 T11 | Valid SYS/INF/catalog package and documented signing process; no security/signature bypass |
| T16 | P0 EXTERNAL | Isolated Windows/GPU load/boot/lifecycle/failure testing | T08–T11 T14 T15 | Actual boot/auth/GSP logs, repeated start/stop/remove, injected failure/TDR, suspend/resume and dumps for failures |
| T17 | P0 EXTERNAL | Display/color correctness verification | T12 T16 | RGB/full range, ramps/gamma/ICC, bit depth/HDR, brightness, internal/external/MUX outputs and resume tests |
| T18 | P0 EXTERNAL | Stock-policy electrical/thermal acceptance | T16 | Measured idle/load clocks/power/temperature/errors, sustained and transition cases; protections unchanged |
| T19 | P0 TODO/EXTERNAL | Test installer and both ordinary + offline recovery paths | T14 T15 T16 | Exact stock/candidate package manifest, retained DriverStore/OEM installer, identity-checked restore and WinRE/Safe Mode tests; no instant rollback promise |
| T20 | P0 TODO | Assemble and announce first test candidate only after required gates | T12 T16–T19; T13 if compute claimed | Version/checksums/exact hardware/limitations/logs, tested install/recovery and explicit functionality labels |
| T21 | P1 EXTERNAL | Optimize against equivalent official-driver workloads | T17 T18 T20 | Repeated comparable timings/bandwidth with output validation, same OS/firmware/power/thermal conditions |
| T22 | P2 TODO/EXTERNAL | Extend to other Ada RTX 40-series and later GPUs | T20 | Capability/profile discovery + per-board/device validation; no generalized unsupported unlock claims |
| T23 | P0 TODO | Required automated code review before any merge | Latest code head | Approved current-head review with no unresolved actionable findings; keep draft otherwise |

T20 does not require an unsupported feature to be falsely advertised: label
boot/load/display/CUDA/performance separately and state exactly what is validated.
A production distribution additionally needs the applicable Microsoft signing/
certification and supported-device acceptance process.

## Firmware compatibility progress

T07 checks exact container release metadata and uniqueness of the selected
sections. The [five-file digest check](../analysis/ada-release-pins.md)
rejects swapped Booters under synthetic pins. The [board policy](../analysis/ada-board-policy.md)
requires an exact PCI and OEM match. Its approval list remains empty.
The [ROM snapshot](../analysis/ada-rom-snapshot.md) passed synthetic FWSEC tests. A trusted package manifest, matching Booter and scrubber provenance,
signature authentication and actual platform inputs are still required.

T08 v0.24 [simulates normal boot through FRTS](../analysis/ada-normal-prefix.md).
T09 v0.25 [prepares the LibOS argument table](../analysis/ada-libos.md).
T09 v0.26 [prepares queue backing and initial RMARGS](../analysis/ada-queue.md).
T06/T09 v0.27 [retains 21 buffers and prepares the command header](../analysis/ada-windows-upstream.md). Next verify publication, RISC-V reset and queue tracking. Upstream v0.2.0 cannot satisfy the installation or recovery gates.
T08 v0.23 adds [FWSEC backing](../analysis/ada-fwsec-owner.md) with adapter handle checks. T06 generation checks remain open.
T08 now checks [FRTS geometry](../analysis/ada-frts-region.md) offline.
The FRTS post-execution check passed simulated comparisons. Hardware
sequencing, launch ownership and real completion evidence remain open.

## Current queue

Astra completed T01–T04. [The role audit](../analysis/ada-hs-roles.md)
records results and intentional differences. T05 passed Windows-host CI at 5ed1e1f5.
T06 has an allocation owner. Device synchronization, DMA visibility and quiescence remain open alongside T07 platform acquisition. The original transfer
patch is already incorporated. Do not reapply it.

## Board update convention

Record task ID, owner, status, exact source commit/hash, command/result, evidence
location, unresolved issue and next action. Keep completed history in the message
board. Do not mark EXTERNAL tasks passed without actual results from the named
platform. Do not merge or change laptop settings merely because a board row exists.
