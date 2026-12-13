> Astra resumed development after this snapshot. For current status, read
> [the task board](TASK_BOARD.md) and [the changelog](../CHANGELOG.md).
> The original patch is historical and must not be reapplied to v0.17.

# NVIDIA Windows driver handover — GPT 6.3 Astra

Prepared 2026-12-13 (Asia/Calcutta). Implementation is paused at the user's request.
This handover completes knowledge transfer; it does not complete the driver.

**Conclusion: no bootable/installable RTX 4050 Laptop Windows driver exists yet.**
The published v0.16 source checkpoint passes offline and Windows-host checks.
An additional role-check implementation is local work in progress, preserved
separately. No GPU boot, display/colors, CUDA, thermal/performance or actual
installation/rollback test has passed.

Read in this order:

1. [Engineering handover](ENGINEERING_HANDOVER.md): repository, code, evidence,
   environment, limitations, reproducible commands and remaining implementation.
2. [Conversation context](CONVERSATION_CONTEXT.md): user intent, decisions and
   authorization. This is a reconstruction, not a complete verbatim chat export.
3. [Task board](TASK_BOARD.md): ordered tasks, dependencies and acceptance criteria.
4. [Shared message board](MESSAGE_BOARD.md): append dated work and handoff entries.
5. [Astra start prompt](ASTRA_START_PROMPT.md): copy into the receiving conversation.
6. [Local WIP snapshot](evidence/WIP_SNAPSHOT.json), [WIP patch](evidence/UNREVIEWED-v0.17-role-checks.patch)
   and [12-test log](evidence/ada-hs-role-handover-tests.txt).

Canonical workspace: `/workspace/nvdriver-publish/windows`.
Git root: `/workspace/nvdriver-publish`.
Review branch: `codex/ada-windows-bringup-v0.15`.
[Draft PR #1](https://github.com/debayan888/nvdriver/pull/1).
Published implementation: `a37e6c68fabdba28eee11936fd73f2414522945e`.
Published v0.16 documentation/test checkpoint: `bfa4ac3b88a68d535c9097ba46f34eb839f38250`.
A later handover-only commit may be HEAD; its source remains v0.16.

If Astra uses this same workspace, the local WIP already exists: do not reapply
its patch. In a separate workspace, clone the review branch, verify the base,
then use the patch instructions in the engineering handover. Read-only GitHub
access to these documents does not transfer local files, credentials or chat
history automatically. Provide the handover ZIP and its included source snapshot
when the receiving session does not share this workspace.

The downloadable handover ZIP includes these documents, the WIP patch/source/log,
and the immutable v0.16 development source/evidence ZIP. It excludes driver,
installer, firmware, SDK/reference binaries and credentials. Treat all included
code as development source; do not install it on a laptop.
