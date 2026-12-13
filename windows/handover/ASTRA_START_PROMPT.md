# Start prompt for GPT 6.3 Astra

Copy the following into the receiving session and attach the handover ZIP if it
does not share the current filesystem:

---

Take over the NVIDIA Windows 11 driver engineering project for
`debayan888/nvdriver`, RTX 4050 Laptop first, then other Ada GPUs. Read the supplied
handover before changing code. Treat it as development source, not a bootable GPU
release. The user wants sustained independent implementation/debugging, correct
colors, preserved stock electrical/thermal protections and tested installation/
recovery before a first candidate. Do not claim faster-than-stock performance or
unlocked physical resources without actual measurements/capability evidence.

If using the same workspace, work in `/workspace/nvdriver-publish/windows`, Git
root `/workspace/nvdriver-publish`, branch `codex/ada-windows-bringup-v0.15`.
Read `AGENTS.md`, `handover/README.md`, `handover/ENGINEERING_HANDOVER.md`,
`handover/CONVERSATION_CONTEXT.md`, `handover/TASK_BOARD.md`,
`handover/MESSAGE_BOARD.md`, `HANDOFF.md` and `docs/BOOT_AND_RECOVERY.md`.

Published v0.16 implementation is `a37e6c68`, tested documentation base `bfa4ac3b`;
later handover-only commits may be HEAD. Draft PR #1 is open and unmerged:
https://github.com/debayan888/nvdriver/pull/1 . The published checkpoint has
120 workspace tests, 44 native host tests and passing Windows-host CI. It has
no Windows kernel/GPU boot, colors/CUDA, thermal/performance or rollback evidence.

There are three preserved local WIP source changes: `src/nvidia/src/gpu.rs`,
`src/nvidia/src/gpu/ada_hs_role.rs`, `src/nvidia/tests/ada_hs_role.rs`.
Do not reset/clean them or reapply their patch when already present. Their 12
host tests pass, including 220 actual-core transport failure cutpoints, but they
have no independent role reference oracle/full promotion gate or new Windows-host
CI. Review T01–T04 first. Preserve exact status and evidence categories.

Do not enable native startup or broaden MMIO permissions just to manufacture
success. A halt is not authentication, role success or GSP readiness. DMA backing
must stay live until proven quiescent after errors. Existing inherited model
responses/fixed telemetry are not hardware facts. Keep all voltage/power/clock/
thermal protections. No bare-metal reset/reboot/security changes or driver load
are authorized by the handover. Follow repository review and hardware-test rules.

Record your initial source/status inspection and claimed task in
`handover/MESSAGE_BOARD.md`, then update the task board and append evidence as you
work. Continue within the user's authorized engineering scope; ask only for
information actually needed for the next dependent step. Keep PRs draft until
implementation/review/device evidence justifies promotion. Do not merge without
the automated approval required by AGENTS.md.

If your session has a separate workspace, use the included immutable v0.16 source
snapshot plus WIP patch/source copies; inspect paths/base before applying. No
credentials, external SDK/firmware or original chat history are transferred
implicitly. Read the conversation summary and ask the user only for missing facts
that cannot be recovered from the supplied artifacts.

---
