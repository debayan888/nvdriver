# Engineering handover: NVIDIA Ada Windows 11 work

Date: 2026-12-13, Asia/Calcutta. Outgoing owner: Codex.
Receiving owner requested by the user: GPT 6.3 Astra. Work is paused for handover.

## 1. Engineering conclusion

The delivered result is an offline-verified Windows driver development foundation,
not a functioning Windows GPU driver. Ada native startup remains unsupported.
There is no installable first candidate, signed SYS/INF/catalog release or EXE
installer. The compiled resident image cannot presently provide the requested
RTX 4050 Laptop graphics/CUDA service. A Windows host compiling/tests passing is
not Windows kernel execution or a GPU boot.

The work implemented substantial checked firmware preparation, ownership, native
boundary and secure-engine sequencing, corrected selected inherited WDDM contracts,
and published a draft PR with reproducible evidence. It did not audit every
function in the entire Linux/Windows repository or establish stock-driver parity.
Historical upstream wave/readiness claims must not be treated as current evidence.

The user wants RTX 4050 Laptop first, then other Ada RTX 40-series and eventually
other GPUs, with measured performance improvements, correct colors, electrical/
thermal protections and reliable recovery. No improvement over the official driver,
physical bandwidth unlock or zero-damage guarantee has been demonstrated. Preserve
stock voltage, power, clock and thermal policy. Physical bus width, fused resources
and OEM limits cannot be assumed unlockable by driver edits.

## 2. Exact source state and repository locations

| Item | Location / identity | Meaning |
|---|---|---|
| User repository | `https://github.com/debayan888/nvdriver` | Existing Linux repository plus Windows companion on a review branch |
| Canonical Git root | `/workspace/nvdriver-publish` | Use this checkout for continuing publication work |
| Windows workspace | `/workspace/nvdriver-publish/windows` | Run companion Cargo/PowerShell commands here |
| Branch | `codex/ada-windows-bringup-v0.15` | Name retained across later checkpoints |
| Draft PR | https://github.com/debayan888/nvdriver/pull/1 | Open, draft; no merge or automated-review approval at handover inspection |
| v0.16 implementation commit | `a37e6c68fabdba28eee11936fd73f2414522945e` | HS sequence, native leases and evidence |
| v0.16 tested documentation head | `bfa4ac3b88a68d535c9097ba46f34eb839f38250` | Source/evidence ZIP base; subsequent handover commits are documentation only |
| Preserved Linux checkout | `/workspace/nvdriver` | Original master at `5879d3b33b13a10df22b403927027ca7c19111af` |
| Older Windows development checkout | `/workspace/nvdriver-windows` | Upstream-based archive/development tree with authorized local changes; not canonical |
| Setup and active-work note | `/workspace/nvdriver-setup` | Tool activation and continuation pointer |
| External references | `/workspace/nvdriver-reference` | SDK/WDK/public-source inputs kept outside repository |

Do not reset, clean or delete either older checkout. Do not assume local WIP is
published. Handover-only commits do not include the three WIP source changes.
Use `git status --short` and `git rev-parse HEAD` before modifying anything.

## 3. Published v0.16 implementation map

| Area | Implemented work | Evidence / source pointers |
|---|---|---|
| Identity/startup/WDK | RTX 4050 Laptop `10DE:28A1` and `10DE:28E1` identification; selected callback slots, calling conventions, query IDs, failure propagation and layouts corrected | `docs/RTX4050_LAPTOP.md`, `analysis/wdk-abi-audit.md`, `kernel-wddm/src/dxgk.rs` |
| Firmware acquisition | DriverDirectoryImage ownership, exact reads, budgets, cleanup and five caller-selected artifact roles | `kernel-wddm/src/firmware.rs`, `analysis/firmware-loading.md`, `analysis/ada-artifact-loading.md` |
| Safe preparation | Bounded ELF/FWSEC/Booter/RISC-V parsing, signature selection, payload/WPR/metadata serializers; no embedded firmware | `src/nvidia/src/gpu/{fwsec,boot_artifacts,gsp_payload,ada_artifacts,ada_wpr}.rs` |
| Memory | Modern physical memory objects, original Dxgkrnl interface capture, logical ADLs, nine independent Ada buffers, pool-owned scratch/state and failure cleanup | `kernel-wddm/src/{wddm_memory,wddm_interface,ada_preparation}.rs` and corresponding analysis notes |
| Falcon DMA | Checked DMA geometry, virtual IMEM base correction, bounded queue/base/command/idle order; owned descriptor/ADL binding | `falcon_dma.rs`, `analysis/falcon-dma.md` |
| Falcon reset | Ada GSP/SEC2 reset, propagation reads, scrub/core selection, strict time/read bounds and phase/status errors | `falcon_reset.rs`, `analysis/falcon-reset.md` |
| Native transport | Restricted per-engine checked MMIO, cancellation/session bounds, monotonic exact-integer QPC and WDK AMD64 access ordering | `kernel-wddm/src/{falcon_io,pci}.rs`, `analysis/native-falcon-io.md` |
| HS launch core | Checked FBIF/coherent transfer, IMEM/DMEM, PKC, BOOTVEC, optional mailbox, CPU alias start/halt; single-use staged token | `falcon_hs.rs`, `analysis/falcon-hs.md` |
| Prepared HS leases | Owner-borrowed plans, exact SEC2 engine-profile check and signature-in-loaded-DMEM preflight | `kernel-wddm/src/ada_preparation.rs`, `tools/check_ada_preparation.py` |
| Build/CI | Independent nested kernel Cargo workspace; source-hashed six-step gate, native Windows-host CI and binary-excluding packaging | `tools/validate_all.ps1`, `tools/package_development_source.py`, root `.github/workflows/windows-ada-offline.yml` |

The native allowlist deliberately excludes HS FBIF, PKC, BOOTVEC, mailbox and
CPU-start access as well as voltage/power/clock controls. The HS sequence is not
called by native StartDevice. Do not widen permissions just to make a test succeed.

A completed reset, a halt, a successful serializer or an owner borrow is not proof
of authentication, coherent publication, DMA quiescence, GSP readiness or a working
driver. Partial DMA/CPU failure may leave hardware active; backing must remain live
until independently proven quiescent. Current safe Rust lifetimes help during
staging, but do not solve the later hardware lifetime/recovery protocol.

## 4. Published validation and its limits

The v0.16 checkpoint records:

- 120 Rust workspace tests and 44 actual-module native host tests. The latter are
  PCI 3, legacy DMA 3, session 5, firmware/lifecycle 13, modern memory 10,
  preparation 5 and restricted I/O 5.
- Six Linux cross-build offline gates, workspace and Windows-target kernel Clippy
  with warnings as errors, formatting and seven PE-gate self-tests.
- Selected static WDK proofs: 366 DDI/NT facts, 60 callback machine shapes,
  89 selected modern-memory facts including seven typed callbacks; separate timer/
  barrier checks. These are selected contracts, not a whole-driver runtime proof.
- 100,030 exact timing conversions; 768 compiled public-source DMA traces;
  480 reset traces, including 40 deliberate strict-timeout differences.
- 432 complete public HS helper comparisons, including 304 timeouts, 21 compiled
  constants/status checks, two negative regressions and ten HS tests covering
  42 I/O/time failure cutpoints. Four lifetime compiler rejections and corresponding
  valid programs pass. Three external production HS records pass geometry/profile
  preflight without execution.
- Resident unsigned Windows-target PE: 76,288 bytes, 30 NT imports, maximum detected
  per-function frame 920 bytes, no forbidden instructions. It omits unused new
  methods. A separate deleted compile-only probe retains 21 exports: 24,064 bytes,
  two NT/two HAL imports, maximum frame 616 bytes, no forbidden instructions.
  Neither image was executed. Per-function frame analysis does not bound runtime
  call depth, IRQL or hardware correctness.

Windows-host evidence:

| Commit | Successful CI run | Scope |
|---|---|---|
| `a37e6c68` | https://github.com/debayan888/nvdriver/actions/runs/48730895406 | Native Windows-host six-step offline gate and seven host-mock suites |
| `bfa4ac3b` | https://github.com/debayan888/nvdriver/actions/runs/48731174421 | Same checks on the v0.16 documentation head |

The workflow uploads logs/JSON only, never an installable driver. Earlier Cloud
artifact downloads were forbidden; raw Windows PE metrics were not retrieved or
asserted. CI/API job success is distinct from raw-artifact inspection.

Published reports are in `reports/ada-v0.16/` and `reports/windows-host-ci/`.
Unchanged reports are reused only where their source hashes match. Older reports
remain historical. The source packager rejects stale source-hashed evidence:
**do not disable that check to package the new WIP**.

Still unrun: Windows kernel driver loading, actual Ada firmware execution,
isolated GPU boot, stock-device captures, graphics/CUDA correctness, colors,
thermal/electrical behavior, sustained performance, sleep/resume/TDR and actual
installation/rollback. There is no pass result for these gates.

## 5. Local WIP left for Astra — NOT published implementation

Only these driver-source changes are local at transfer:

```text
 M windows/src/nvidia/src/gpu.rs
?? windows/src/nvidia/src/gpu/ada_hs_role.rs
?? windows/src/nvidia/tests/ada_hs_role.rs
```

The module adds public-source-derived scrubber, Booter Load and Booter Unload
role checks with explicit reset/HS boundaries. `CoreRoleIo` composes the actual
bounded reset and HS implementations over a supplied transport. It adds no native
startup call or allowlist access. Important logic:

- Ada scrubber skip requires the `31:29` handoff field at scratch `0x1180fc` to be
  at least 3. Otherwise require a SEC2 image, reset, execute, and recheck completion.
- Booter arguments split a 64-bit address into low/high mailboxes. Read prior
  mailboxes for diagnostics; after HS execution, require mailbox 0 to be zero.
  Mailbox 1 is diagnostic. Missing/failed requested readbacks cannot become success.
- Unload handles caller-supplied full-chip-reset/GC6 state, masked WPR2-up checks,
  skip paths, `0xff` versus `0xdeaddead` default arguments, nonzero address override
  and the required final WPR2 state.
- Reset failure stops unload immediately. This deliberately differs from the
  public wrapper's assertion-only continuation. Invalid/poison control words also
  fail explicitly. Transport/status/phase and diagnostic mailbox data are retained.

The interrupted test actually completed. On 2026-12-13 it was rerun serially for
handover: **12/12 tests passed**, including 14 role-boundary fault positions and
**220 actual-core adapter transport cutpoints**. See the included test log and
source-hash snapshot. These are scripts/mocks, not hardware or Windows execution.

Do not call this v0.17 released or fully verified. Missing WIP work:

1. Independent compiled-public-C role oracle with exact reference boundaries,
   field/status proofs and explicit classification of stricter differences.
2. Full workspace/kernel lint/offline gate for this source state, source-hashed
   reports and updated retained-method PE coverage. The published 120-test gate
   predates WIP; do not claim a new 132-test full gate has passed.
3. Review all API invariants, including independent SEC2 validation at the public
   `CoreRoleIo::execute_hs` boundary, caller state freshness, lifetime/coherency and
   quiescence obligations. Current role wrappers validate SEC2 before execution.
4. Review completed role results separately from authentication/GSP readiness.
5. Documentation, source bundle guards, code review and Windows-host CI before
   promoting or publishing the WIP as an implementation checkpoint.

Do not apply the patch in the current workspace: it is already present.
For a separate full repository clone, start at the v0.16 code base (or later
handover-only commit), ensure no source conflicts, and run from the Git root:

```sh
git apply --check windows/handover/evidence/UNREVIEWED-v0.17-role-checks.patch
git apply windows/handover/evidence/UNREVIEWED-v0.17-role-checks.patch
```

The patch preserves new files as well as the tracked module declaration. For a
source-only ZIP checkout whose root is the Windows workspace rather than the
parent Git repository, use the `wip/windows/` source copies in the handover bundle
instead; inspect paths before copying. Keep the published v0.16 ZIP immutable.

## 6. Environment and reference provenance

Activate the existing Linux tool environment:

```sh
cd /workspace/nvdriver-publish/windows
source /workspace/nvdriver-setup/activate.sh
export WDK_KM_LIB_DIR=/workspace/nvdriver-reference/wdk-package/c/Lib/10.0.26100.0/km/x64
```

Pinned Windows companion toolchain: Rust 1.100.1, Windows MSVC target,
PowerShell 7.5.4 for Linux cross-builds and LLVM 19 tools on PATH. Rust reports its
own compiler LLVM version separately. CARGO_HOME/RUSTUP_HOME and installed tools
are under `/workspace`. No GPU/KVM/Windows device is attached here. GitHub Windows
runners provided host compilation/mock testing only.

| Reference | Pin / location |
|---|---|
| Windows upstream base | `859a5fbadcbfa6f08ed01ec3811b67622f43e165`; see `UPSTREAM.md` |
| Linux base | `5879d3b33b13a10df22b403927027ca7c19111af`; `/workspace/nvdriver` |
| NVIDIA OGKM | `f6913565e860631c94879f463d0f3e0a7e7da9e2`, 620.85.02; `/workspace/nvdriver-reference/ogkm` |
| Microsoft DDI docs | `7515063cea4c9e98db6a92986c5b4ddb0463fd16`; `/workspace/nvdriver-reference/wdk` |
| WDK / SDK headers | 10.0.26100.0, external `wdk-package/c/Include` and `sdk-package/c/Include` |
| WDK import libraries | `wdk-package/c/Lib/10.0.26100.0/km/x64`; hashes recorded in build evidence |
| Nouveau FW headers | `/workspace/nvdriver-reference/nouveau`; individual hashes in evidence |

Read `AGENTS.md`, `docs/WDK_COMPAT.md`, `docs/KERNEL_COMPAT.md`,
`docs/PARITY_AND_UNLOCKS.md`, `docs/GPU_BRINGUP_GUIDE.md` and relevant analysis
before changing firmware/WDDM paths. Safe core/ABI forbid unsafe code. Unsafe is
restricted to thin native boundaries. Driver code remains pure no_std Rust.
Do not copy proprietary binaries, firmware, SDK headers or extracted reference
C into the repository. Public reference compilation occurs outside it.

Relevant external WIP references already read:

```text
src/nvidia/src/kernel/gpu/gsp/arch/ada/kernel_gsp_ad102.c
  _kgspIsScrubberCompleted, kgspExecuteScrubberIfNeeded_AD102
src/nvidia/src/kernel/gpu/gsp/arch/turing/kernel_gsp_booter_tu102.c
  s_executeBooterUcode_TU102, kgspExecuteBooterLoad_TU102,
  kgspExecuteBooterUnloadIfNeeded_TU102
src/nvidia/src/kernel/gpu/gsp/arch/turing/kernel_gsp_tu102.c
  kgspIsWpr2Up_TU102, kgspBootstrap_TU102,
  kgspPrepareScrubberImageIfNeeded_TU102
published Ada GC6 / Turing FB headers and nvstatuscodes.h
```

Future orchestration still needs the complete surrounding call graph/platform
contracts; these selected public helpers are not observed stock Windows behavior.

## 7. Reproduction without loading a driver

```sh
# Only the local WIP tests; does not certify the full gate.
cargo test --locked -p nv-win-core --test ada_hs_role -- --test-threads=1 --nocapture

# Published/current source offline gate, explicitly a Linux cross-build.
pwsh -NoProfile -File tools/validate_all.ps1 -CrossCompile

# Actual native modules with host mocks; no hardware.
python3 tools/check_pci_boundary.py
python3 tools/check_dma_boundary.py
python3 tools/check_gsp_session_boundary.py
python3 tools/check_firmware_boundary.py
python3 tools/check_wddm_memory.py
python3 tools/check_ada_preparation.py
python3 tools/check_falcon_io.py
python3 tools/check_wddm_memory_codegen.py

# Public-reference HS/DMA/reset checks require external pinned inputs.
python3 tools/check_falcon_hs.py --open-gpu-root /workspace/nvdriver-reference/ogkm
python3 tools/check_falcon_dma.py --open-gpu-root /workspace/nvdriver-reference/ogkm
python3 tools/check_falcon_reset.py --open-gpu-root /workspace/nvdriver-reference/ogkm
```

On an actual Windows development host, the offline gate is:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File tools/validate_all.ps1
```

No command above installs a driver. Inspect each script's `--help` and documented
external inputs before changing tool/environment versions. Run required checks
for the source actually being promoted; keep historical and new reports separate.

## 8. Remaining product and release work

The ordered task board is the work queue. Major gaps are authentic artifact/
release selection; OEM VBIOS/fuse/platform acquisition; FWSEC/FRTS; coherent DMA
publication and quiescent teardown; role orchestration/scrubber ordering; GSP
bootstrap/status queues/RPC; real WDDM caps, segments, allocation, paging,
scheduling, interrupts/fences/TDR; graphics user-mode integration and CUDA; laptop
panel/MUX/power, stop/remove/reset and sleep/resume behavior.

Existing inherited handlers include model behavior, fixed telemetry and
unconditional capability responses. These cannot be accepted as real device
measurements or advertised support. Full IOMMU support is not established by the
modern allocation helper; legacy paths remain. No RISC-V release, role mailbox or
firmware-ready value may be fabricated to move startup forward.

Before a user test candidate: exact supported hardware/build/package manifest,
offline gate, native packaging/signing validation, stock baseline captures,
isolated debugger-attached Windows/GPU boot and lifecycle checks, graphics/CUDA
correctness, colors, thermal/power checks and tested install/recovery. A laptop
desktop driven by the integrated GPU does not prove the NVIDIA driver works.

Recovery must include exact stock/candidate DriverStore identities, retained OEM/
NVIDIA installers, normal restoration and verified offline WinRE/Safe Mode steps.
An EXE wrapper cannot recover Windows that cannot boot. Instant rollback or
recovery without a power cycle cannot be guaranteed. Do not ship generic delete-all
or guessed package/drive commands. See `docs/BOOT_AND_RECOVERY.md`.

No driver load, GPU reset/rebind, reboot, security setting change or bare-metal
experiment has been performed. Repository rules require specific user approval
for bare-metal security/power/high-risk actions. Preserve that boundary; the user
requested source engineering here and testing later, not an unsolicited hardware
experiment. Automated review approval on the latest code head is required before
merge; no merge is authorized by this handover.

## 9. Artifacts and access

Immutable v0.16 development source/evidence ZIP:

```text
/workspace/nvdriver-publish/windows/target/rtx4050-development-source-v0.16.zip
332 entries; 1,345,626 bytes
SHA-256 8a7f31bc1199217785dd87f8e38e00a3c106a621499ad9e2bffe67c6b15eb0a3
```

It contains no SYS/EXE/firmware/SDK binary. It is not an installation candidate.
The handover ZIP includes it, this folder, WIP source copies/patch and evidence.
Its own external checksum and per-file manifest verify transfer integrity.

GitHub documents are readable on the review branch while accessible to the
recipient. Local paths require the shared workspace. A new chat does not obtain
this conversation automatically; provide `ASTRA_START_PROMPT.md` and the handover
bundle. `CONVERSATION_CONTEXT.md` captures the available user requests and
engineering decisions; the complete verbatim chat is not exported by this task.

Update `MESSAGE_BOARD.md` and `TASK_BOARD.md` as work proceeds, recording exact
source commit/hash, validation scope and next owner. Never overwrite prior entries
or mark hardware validation passed from a host mock or compile result.
