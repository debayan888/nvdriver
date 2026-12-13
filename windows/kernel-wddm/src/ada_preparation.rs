//! CPU preparation of independent Ada boot buffers through WDDM memory objects.
//! Preparation never executes firmware. The separate simulation below cannot prove
//! signature/OEM compatibility. Native startup does not invoke this stage yet.

use crate::laptop_boot::LaptopBootPlan;
use crate::nt::{ExAllocatePool2, ExFreePoolWithTag, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED};
use crate::wddm_interface::BoundMemoryCallbacks;
use crate::wddm_memory::{AllocationKind, CachePolicy, WddmMemory};
use core::{mem, ptr};
use nv_win_abi::{NtStatus, NvStatus};
use nv_win_core::gpu::ada_wpr::{AdaFrtsRegion, FramebufferInputs, SysmemBuffers};
use nv_win_core::gpu::falcon_dma::HsDmaPlan;
use nv_win_core::gpu::falcon_hs::HsLaunchPlan;
use nv_win_core::gpu::falcon_reset::AdaFalcon;
use nv_win_core::gpu::fwsec::HsUcode;
use nv_win_core::gpu::gsp_boot::PageRun;
use nv_win_core::gpu::gsp_payload::{PayloadBuffer, PayloadSink, CRASH_REPORT_BYTES};
use nv_win_core::gpu::{
    ada_hs_role::{scrubber_if_needed, CoreRoleIo, RoleError, RoleOutcome},
    ada_libos::{AdaLibos, LOGS, PAGE},
    ada_queue::{NormalArgs, QueuePlan, PAGE_COUNT, SHARED_BYTES},
    ada_wpr::FrtsError,
    falcon_hs::{HsError, HsLimits, MailboxInputs},
    falcon_reset::{self, FalconResetIo, ResetBudget, ResetError, ResetReport},
};

#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub enum PreparedBuffer {
    Metadata,
    PageTables,
    Firmware,
    Bootloader,
    Signature,
    CrashReport,
    BooterLoad,
    BooterUnload,
    Scrubber,
    FwsecFrts,
    LibosTable,
    LogInit,
    LogIntr,
    LogRm,
    LogMnoc,
    LogDbg,
    LogRoot,
    LogRmon,
    LogKernel,
    RmArgs,
    Queues,
}
/// Three SEC2 images and the GSP FWSEC image derived from the matched ROM.
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
pub enum PreparedHs {
    BooterLoad,
    BooterUnload,
    Scrubber,
    FwsecFrts,
}
const COUNT: usize = PreparedBuffer::Queues as usize + 1;
const FIRST_LOG: usize = PreparedBuffer::LogInit as usize;
const QUEUES: usize = PreparedBuffer::Queues as usize;
const RM: usize = PreparedBuffer::RmArgs as usize;
const TABLE: usize = PreparedBuffer::LibosTable as usize;
const _: () = assert!(FIRST_LOG + LOGS.len() == RM);

/// Initial physical normal boot profile, no optional OOM or recovery descriptors.
#[derive(Clone, Copy)]
pub struct BootInputs {
    pub platform: FramebufferInputs,
    pub args: NormalArgs,
    pub logging: bool,
}

struct State {
    buffers: [Option<WddmMemory>; COUNT],
    runs: *mut PageRun,
    queue_runs: [PageRun; PAGE_COUNT],
    libos_address: u64,
    run_capacity: usize,
    run_count: usize,
    normal_boot_argument: u64,
    frts: Option<AdaFrtsRegion>,
    scratch: [u8; 4096],
    hs: [HsUcode; 4],
}

/// Pool-owned preparation state keeps the page scratch/owners off kernel stack.
/// Successful return means prepared CPU bytes, not authenticated/running firmware.
pub struct AdaPreparedMemory {
    state: *mut State,
}
/// Persistent ownership once a device may have learned any boot address.
/// Install in adapter storage *before* publication. Dropping this object strands
/// allocations deliberately: there is no safe implicit release after a timeout.
/// The adapter must retain it across failure and recover it during teardown.
#[must_use = "retain in the adapter until all GPU accesses have stopped"]
pub struct AdaDmaBacking {
    memory: mem::ManuallyDrop<AdaPreparedMemory>,
    prefix_attempted: bool,
}

/// Offline transport only. No implementation for NativeFalconIo. Require a
/// physical GSP client outside full-chip reset, with exclusive live access.
pub trait BootSimulation: FalconResetIo {
    fn access(&mut self) -> Result<BootAccess, NvStatus>;
}

/// Observations for the simulation. No native lifecycle lock is implied.
#[derive(Clone, Copy)]
pub struct BootAccess {
    pub virtualized: bool,
    pub gsp_client: bool,
    pub full_chip_reset: bool,
}

fn check_access(io: &mut impl BootSimulation) -> Result<(), PrefixError> {
    let state = io.access().map_err(PrefixError::Access)?;
    if state.virtualized || !state.gsp_client {
        return Err(PrefixError::Access(NvStatus::NOT_SUPPORTED));
    }
    if state.full_chip_reset {
        return Err(PrefixError::Access(
            nv_win_core::gpu::ada_hs_role::GPU_IN_FULLCHIP_RESET,
        ));
    }
    Ok(())
}

#[derive(Debug)]
pub enum PrefixError {
    AlreadyAttempted,
    Preparation(NtStatus),
    Access(NvStatus),
    Scrubber(RoleError),
    GspReset(ResetError),
    Fwsec(HsError),
    Completion(FrtsError),
}

impl AdaDmaBacking {
    /// Normal boot through FRTS only, following kgspBootstrap_TU102. Borrow
    /// both images and the expected region from this retained allocation set.
    /// Never retry this prefix on the same owner, even after partial failure.
    /// Success permits no inference about RISC-V, RPCs or DMA quiescence.
    #[inline(never)]
    pub fn simulate_normal_prefix(
        &mut self,
        io: &mut impl BootSimulation,
        chip: u32,
        budget: ResetBudget,
        limits: HsLimits,
    ) -> Result<(RoleOutcome, ResetReport), PrefixError> {
        if self.prefix_attempted {
            return Err(PrefixError::AlreadyAttempted);
        }
        self.prefix_attempted = true;
        let scrubber = self
            .memory
            .hs_launch_lease(PreparedHs::Scrubber)
            .map_err(PrefixError::Preparation)?;
        let fwsec = self
            .memory
            .hs_launch_lease(PreparedHs::FwsecFrts)
            .map_err(PrefixError::Preparation)?;
        let region = self
            .memory
            .frts_region()
            .map_err(PrefixError::Preparation)?;
        check_access(io)?;
        let scrub = scrubber_if_needed(
            &mut CoreRoleIo::new(io, chip, budget, limits),
            Some(scrubber.plan()),
        )
        .map_err(PrefixError::Scrubber)?;
        check_access(io)?;
        let reset =
            falcon_reset::reset(io, AdaFalcon::Gsp, chip, budget).map_err(PrefixError::GspReset)?;
        check_access(io)?;
        fwsec
            .plan()
            .stage(io, MailboxInputs::default(), limits)
            .and_then(|stage| stage.start_and_wait())
            .map_err(PrefixError::Fwsec)?;
        region
            .check_completion(|register| io.read32(register))
            .map_err(PrefixError::Completion)?;
        Ok((scrub, reset))
    }

    /// Only a live, prepared owner can enter the device-visible lifetime.
    /// No cache publication, hardware submission or synchronization happens here.
    pub fn retain(memory: AdaPreparedMemory) -> Result<Self, NtStatus> {
        if memory.state.is_null() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        Ok(Self {
            memory: mem::ManuallyDrop::new(memory),
            prefix_attempted: false,
        })
    }

    /// The mutable borrow prevents concurrent submission through this owner.
    /// It does not order other engines or accesses outside this API.
    pub fn lease(&mut self, role: PreparedHs) -> Result<PreparedHsLease<'_>, NtStatus> {
        self.memory.hs_launch_lease(role)
    }

    /// Access the original region after staging, without reclaiming active DMA backing.
    pub fn frts_region(&self) -> Result<&AdaFrtsRegion, NtStatus> {
        self.memory.frts_region()
    }

    /// GPU address of this owner's LibOS table, distinct from WPR metadata.
    pub fn libos_address(&self) -> u64 {
        // Retain rejects closed owners and reclamation consumes self.
        unsafe { (*self.memory.state).libos_address }
    }

    pub fn normal_boot_argument(&self) -> u64 {
        self.memory.normal_boot_argument()
    }

    /// Recover ordinary Drop only after the hardware lifetime ends.
    ///
    /// # Safety
    /// PASSIVE_LEVEL with adapter and callbacks live. Exclude all new submissions,
    /// prove every engine and firmware consumer has ceased accessing these pages,
    /// and finish required coherency operations. A CPU halt, timeout, cancellation
    /// or a successful role result alone cannot establish these conditions.
    pub unsafe fn into_quiescent(self) -> AdaPreparedMemory {
        mem::ManuallyDrop::into_inner(self.memory)
    }
}

/// Retains the owning allocation borrow for a prepared SEC2 or GSP launch plan. This
/// is not an authentication/quiescence certificate; hardware is not accessed.
pub struct PreparedHsLease<'a> {
    _owner: &'a AdaPreparedMemory,
    plan: HsLaunchPlan,
}
impl PreparedHsLease<'_> {
    pub fn plan(&self) -> &HsLaunchPlan {
        &self.plan
    }
}
impl AdaPreparedMemory {
    /// # Safety
    /// PASSIVE_LEVEL for construction/access/Drop. Use a genuine live binding
    /// and keep its adapter/callback code alive until all buffers are released.
    /// Sources/platform policy must be validated separately. No GPU may access
    /// these pages while preparing or releasing them; if addresses are later
    /// submitted to hardware, the caller must prove DMA quiescence before Drop.
    /// `max_bytes` limits newly prepared backing plus private state/scratch.
    #[inline(never)]
    pub unsafe fn prepare(
        binding: &BoundMemoryCallbacks,
        boot: &LaptopBootPlan<'_>,
        inputs: BootInputs,
        highest_physical: u64,
        highest_device: u64,
        max_bytes: usize,
    ) -> Result<Self, NtStatus> {
        if binding.adapter_handle() != boot.adapter() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        if inputs.args.paging_config != u32::from(inputs.platform.paging_config) {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        // No secure transport exists here. Never silently downgrade a request.
        if inputs.args.secure_ai || inputs.args.confidential_compute {
            return Err(NtStatus::NOT_SUPPORTED);
        }
        let artifacts = boot.artifacts();
        let sizes = artifacts.payload().sizes();
        let size = |bytes: u64| usize::try_from(bytes).map_err(|_| NtStatus::INVALID_PARAMETER);
        let mut requested = [0usize; COUNT];
        requested[..TABLE].copy_from_slice(&[
            4096,
            size(sizes.page_table_bytes)?,
            size(sizes.firmware_alloc_bytes)?,
            artifacts.bootloader().allocation_bytes(),
            size(sizes.signature_alloc_bytes)?,
            CRASH_REPORT_BYTES,
            artifacts.booter_load().layout().ucode.image_len as usize,
            artifacts.booter_unload().layout().ucode.image_len as usize,
            artifacts.scrubber().layout().ucode.image_len as usize,
            boot.image_bytes(),
        ]);
        requested[TABLE] = PAGE;
        for (slot, log) in requested[FIRST_LOG..RM].iter_mut().zip(&LOGS) {
            *slot = log.allocation_bytes();
        }
        requested[RM] = PAGE;
        requested[QUEUES] = SHARED_BYTES;
        let run_capacity = requested[PreparedBuffer::Firmware as usize] / 4096;
        let run_bytes = run_capacity
            .checked_mul(mem::size_of::<PageRun>())
            .ok_or(NtStatus::INVALID_PARAMETER)?;
        if run_bytes == 0 || run_bytes > isize::MAX as usize {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let mut total = mem::size_of::<State>()
            .checked_add(run_bytes)
            .ok_or(NtStatus::INVALID_PARAMETER)?;
        for bytes in requested {
            let capacity = bytes.checked_add(4095).ok_or(NtStatus::INVALID_PARAMETER)? & !4095;
            if capacity == 0 || capacity > isize::MAX as usize {
                return Err(NtStatus::INVALID_PARAMETER);
            }
            total = total
                .checked_add(capacity)
                .ok_or(NtStatus::INVALID_PARAMETER)?;
        }
        if total > max_bytes {
            return Err(NtStatus::INSUFFICIENT_RESOURCES);
        }
        let raw = unsafe {
            ExAllocatePool2(POOL_FLAG_NON_PAGED, mem::size_of::<State>(), NVWIN_POOL_TAG)
        };
        if raw.is_null() {
            return Err(NtStatus::INSUFFICIENT_RESOURCES);
        }
        if !(raw as usize).is_multiple_of(mem::align_of::<State>()) {
            unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
            return Err(NtStatus::UNSUCCESSFUL);
        }
        // Do not construct a >4 KiB State temporary or assume enum zero layouts.
        // Initialize private storage and each Option explicitly in its pool slot.
        for index in 0..mem::size_of::<State>() {
            unsafe { ptr::write_volatile(raw.cast::<u8>().add(index), 0) };
        }
        let state = raw.cast::<State>();
        for index in 0..COUNT {
            unsafe {
                ptr::addr_of_mut!((*state).buffers)
                    .cast::<Option<WddmMemory>>()
                    .add(index)
                    .write(None)
            };
        }
        unsafe { ptr::addr_of_mut!((*state).frts).write(None) };
        let owner = Self { state };
        let state = unsafe { &mut *state };
        state.run_capacity = run_capacity;
        state.runs =
            unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, run_bytes, NVWIN_POOL_TAG) }.cast();
        if state.runs.is_null() {
            return Err(NtStatus::INSUFFICIENT_RESOURCES);
        }
        if !(state.runs as usize).is_multiple_of(mem::align_of::<PageRun>()) {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        // Only integer PageRun storage is zero-valid; writes below replace used entries.
        for index in 0..run_bytes {
            unsafe { ptr::write_volatile(state.runs.cast::<u8>().add(index), 0) };
        }
        for (index, bytes) in requested.into_iter().enumerate() {
            let kind = if index == PreparedBuffer::Firmware as usize || index == QUEUES {
                AllocationKind::Pages
            } else {
                AllocationKind::Contiguous
            };
            state.buffers[index] = Some(unsafe {
                WddmMemory::allocate(
                    binding.callbacks(),
                    binding.adapter_handle(),
                    bytes,
                    highest_physical,
                    highest_device,
                    CachePolicy::Cached,
                    kind,
                )
            }?);
        }
        unsafe { Self::populate(state, boot, inputs) }?;
        for role in [
            PreparedHs::BooterLoad,
            PreparedHs::BooterUnload,
            PreparedHs::Scrubber,
            PreparedHs::FwsecFrts,
        ] {
            owner.hs_launch_lease(role)?;
        }
        Ok(owner)
    }

    #[inline(never)]
    unsafe fn geometry(state: &mut State, inputs: BootInputs) -> Result<SysmemBuffers, NtStatus> {
        let runs = unsafe { core::slice::from_raw_parts_mut(state.runs, state.run_capacity) };
        state.run_count = state.buffers[PreparedBuffer::Firmware as usize]
            .as_ref()
            .unwrap()
            .page_runs(runs)?;
        let runs = &runs[..state.run_count];
        let mut extents = [PageRun::new(0, 0); COUNT];
        for (index, buffer) in state.buffers.iter().enumerate() {
            if index == PreparedBuffer::Firmware as usize || index == QUEUES {
                continue;
            }
            let mut one = [PageRun::new(0, 0)];
            if buffer.as_ref().unwrap().page_runs(&mut one)? != 1 {
                return Err(NtStatus::UNSUCCESSFUL);
            }
            extents[index] = one[0];
        }
        let overlaps = |a: PageRun, b: PageRun| -> Result<bool, NtStatus> {
            if a.bytes == 0 || b.bytes == 0 {
                return Ok(false);
            }
            let a_end = a.dma.checked_add(a.bytes).ok_or(NtStatus::UNSUCCESSFUL)?;
            let b_end = b.dma.checked_add(b.bytes).ok_or(NtStatus::UNSUCCESSFUL)?;
            Ok(a.dma < b_end && b.dma < a_end)
        };
        for (index, extent) in extents.iter().copied().enumerate() {
            for other in extents[index + 1..]
                .iter()
                .copied()
                .chain(runs.iter().copied())
            {
                if overlaps(extent, other)? {
                    return Err(NtStatus::UNSUCCESSFUL);
                }
            }
        }
        let count = state.buffers[QUEUES]
            .as_ref()
            .unwrap()
            .page_runs(&mut state.queue_runs)?;
        for &queue in &state.queue_runs[..count] {
            for &other in runs.iter().chain(&extents[..TABLE]) {
                if overlaps(queue, other)? {
                    return Err(NtStatus::UNSUCCESSFUL);
                }
            }
        }
        state.libos_address = unsafe {
            Self::prepare_libos(
                &mut state.buffers,
                &extents,
                &state.queue_runs[..count],
                inputs,
            )
        }?;
        Ok(SysmemBuffers {
            metadata: extents[0].dma,
            page_tables: extents[1].dma,
            bootloader: extents[3].dma,
            signature: extents[4].dma,
            crash_report: extents[5].dma,
        })
    }

    // All buffers are private and live. Validate the queue against all LibOS
    // allocations before publishing any of the descriptor bytes.
    #[inline(never)]
    unsafe fn prepare_libos(
        buffers: &mut [Option<WddmMemory>; COUNT],
        extents: &[PageRun; COUNT],
        runs: &[PageRun],
        inputs: BootInputs,
    ) -> Result<u64, NtStatus> {
        let logs = core::array::from_fn(|i| extents[FIRST_LOG + i]);
        let lib = AdaLibos::new(extents[TABLE], logs, extents[RM], None)
            .map_err(|_| NtStatus::UNSUCCESSFUL)?;
        let queue = QueuePlan::new(&lib, runs).map_err(|_| NtStatus::UNSUCCESSFUL)?;
        for (i, buf) in buffers[FIRST_LOG..RM].iter_mut().enumerate() {
            lib.prepare_log(i, unsafe { buf.as_mut().unwrap().storage_mut() })
                .map_err(|_| NtStatus::INVALID_PARAMETER)?;
        }
        let (before, tail) = buffers.split_at_mut(QUEUES);
        let shared = unsafe { tail[0].as_mut().unwrap().storage_mut() };
        let page = unsafe { before[RM].as_mut().unwrap().storage_mut() };
        queue
            .prepare(shared, page, inputs.args)
            .map_err(|_| NtStatus::INVALID_PARAMETER)?;
        lib.write_table(inputs.logging, unsafe {
            before[TABLE].as_mut().unwrap().storage_mut()
        })
        .map_err(|_| NtStatus::INVALID_PARAMETER)?;
        Ok(lib.table_address())
    }

    #[inline(never)]
    unsafe fn populate(
        state: &mut State,
        boot: &LaptopBootPlan<'_>,
        inputs: BootInputs,
    ) -> Result<(), NtStatus> {
        let artifacts = boot.artifacts();
        let addresses = unsafe { Self::geometry(state, inputs) }?;
        let runs = unsafe { core::slice::from_raw_parts(state.runs, state.run_count) };
        let handoff = artifacts
            .handoff(inputs.platform, addresses)
            .map_err(|_| NtStatus::INVALID_PARAMETER)?;
        // Split disjoint fields instead of aliasing the scratch page with the sink.
        let State {
            buffers, scratch, ..
        } = state;
        let mut sink = Sink { buffers };
        handoff
            .write_payload(runs, scratch, &mut sink)
            .map_err(NtStatus::from_nv_status)?;
        let mut write = |role: PreparedBuffer,
                         operation: &mut dyn FnMut(&mut [u8]) -> Result<usize, NtStatus>|
         -> Result<(), NtStatus> {
            let buffer = sink.buffers[role as usize].as_mut().unwrap();
            let length = buffer.len();
            operation(unsafe { &mut buffer.storage_mut()[..length] })?;
            Ok(())
        };
        write(PreparedBuffer::Metadata, &mut |out| {
            handoff
                .write_metadata(out)
                .map_err(|_| NtStatus::INVALID_PARAMETER)
        })?;
        write(PreparedBuffer::Bootloader, &mut |out| {
            handoff
                .write_bootloader(out)
                .map_err(|_| NtStatus::INVALID_PARAMETER)
        })?;
        write(PreparedBuffer::BooterLoad, &mut |out| {
            artifacts
                .booter_load()
                .write_image(out)
                .map_err(|_| NtStatus::INVALID_PARAMETER)
        })?;
        write(PreparedBuffer::BooterUnload, &mut |out| {
            artifacts
                .booter_unload()
                .write_image(out)
                .map_err(|_| NtStatus::INVALID_PARAMETER)
        })?;
        write(PreparedBuffer::Scrubber, &mut |out| {
            artifacts
                .scrubber()
                .write_image(out)
                .map_err(|_| NtStatus::INVALID_PARAMETER)
        })?;
        let fwsec = boot
            .frts(handoff.frts_region())
            .map_err(|_| NtStatus::INVALID_PARAMETER)?;
        let buffer = sink.buffers[PreparedBuffer::FwsecFrts as usize]
            .as_mut()
            .unwrap();
        let length = buffer.len();
        if fwsec.required_image_bytes() != length {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let prepared = fwsec
            .write_image(unsafe { &mut buffer.storage_mut()[..length] })
            .map_err(|_| NtStatus::INVALID_PARAMETER)?;
        state.hs = [
            artifacts.booter_load().layout().ucode,
            artifacts.booter_unload().layout().ucode,
            artifacts.scrubber().layout().ucode,
            prepared.ucode,
        ];
        state.normal_boot_argument = handoff.normal_boot_argument();
        state.frts = Some(handoff.into_frts_region());
        Ok(())
    }
    /// Plan from this owner's retained descriptor and actual ADL address. No
    /// caller-supplied descriptor can be paired with a different prepared image.
    /// Returned addresses do not extend ownership: preserve this allocation and
    /// establish publication/coherency/quiescence before any later native DMA.
    pub fn hs_dma_plan(&self, role: PreparedHs) -> Result<HsDmaPlan, NtStatus> {
        let (buffer, descriptor) = self.hs_view(role)?;
        let mut run = [PageRun::new(0, 0)];
        if buffer.page_runs(&mut run)? != 1 {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        HsDmaPlan::new(descriptor, run[0].dma, buffer.len()).map_err(NtStatus::from_nv_status)
    }
    /// Binds the plan to this allocation and its retained descriptor. Require the
    /// exact engine for each role before exposing a launch lease.
    /// Keep the lease/image alive, publish coherent bytes and establish reset
    /// before staging. Never free backing after partial DMA/CPU failure until
    /// hardware quiescence is independently proven. Native execution is disabled.
    pub fn hs_launch_lease(&self, role: PreparedHs) -> Result<PreparedHsLease<'_>, NtStatus> {
        let (buffer, descriptor) = self.hs_view(role)?;
        let engine = match (role, descriptor.engine_id) {
            (PreparedHs::FwsecFrts, 0x400) => AdaFalcon::Gsp,
            (PreparedHs::BooterLoad | PreparedHs::BooterUnload | PreparedHs::Scrubber, 1) => {
                AdaFalcon::Sec2
            }
            _ => return Err(NtStatus::NOT_SUPPORTED),
        };
        let mut run = [PageRun::new(0, 0)];
        if buffer.page_runs(&mut run)? != 1 {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        let plan = HsLaunchPlan::new(engine, descriptor, run[0].dma, buffer.len())
            .map_err(NtStatus::from_nv_status)?;
        Ok(PreparedHsLease { _owner: self, plan })
    }
    fn hs_view(&self, role: PreparedHs) -> Result<(&WddmMemory, &HsUcode), NtStatus> {
        if self.state.is_null() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let state = unsafe { &*self.state };
        let index = role as usize;
        let buffer = state.buffers[PreparedBuffer::BooterLoad as usize + index]
            .as_ref()
            .ok_or(NtStatus::UNSUCCESSFUL)?;
        Ok((buffer, &state.hs[index]))
    }

    /// Only available before release or transfer to the persistent DMA owner.
    pub fn frts_region(&self) -> Result<&AdaFrtsRegion, NtStatus> {
        if self.state.is_null() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        unsafe { (*self.state).frts.as_ref() }.ok_or(NtStatus::UNSUCCESSFUL)
    }

    pub fn normal_boot_argument(&self) -> u64 {
        if self.state.is_null() {
            0
        } else {
            unsafe { (*self.state).normal_boot_argument }
        }
    }
    /// # Safety
    /// PASSIVE_LEVEL; exclude concurrent GPU/CPU writes for this borrow.
    pub unsafe fn bytes(&self, role: PreparedBuffer) -> &[u8] {
        if self.state.is_null() {
            return &[];
        }
        let buffer = unsafe { (*self.state).buffers[role as usize].as_ref().unwrap() };
        unsafe { &buffer.storage()[..buffer.len()] }
    }
    /// # Safety
    /// PASSIVE_LEVEL; genuine callbacks/adapter live and all GPU DMA quiescent.
    pub unsafe fn close(&mut self) {
        let raw = mem::replace(&mut self.state, ptr::null_mut());
        if raw.is_null() {
            return;
        }
        let runs = unsafe { (*raw).runs };
        if !runs.is_null() {
            unsafe { ExFreePoolWithTag(runs.cast(), NVWIN_POOL_TAG) };
        }
        unsafe {
            ptr::drop_in_place(raw);
            ExFreePoolWithTag(raw.cast(), NVWIN_POOL_TAG)
        };
    }
}
impl Drop for AdaPreparedMemory {
    fn drop(&mut self) {
        unsafe { self.close() };
    }
}

struct Sink<'a> {
    buffers: &'a mut [Option<WddmMemory>; COUNT],
}
impl PayloadSink for Sink<'_> {
    fn write(&mut self, role: PayloadBuffer, offset: u64, bytes: &[u8]) -> Result<(), NvStatus> {
        let index = match role {
            PayloadBuffer::PageTables => 1,
            PayloadBuffer::Firmware => 2,
            PayloadBuffer::Signature => 4,
            PayloadBuffer::CrashReport => 5,
        };
        let buffer = self.buffers[index]
            .as_mut()
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        let start = usize::try_from(offset).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        let end = start
            .checked_add(bytes.len())
            .filter(|end| *end <= buffer.len())
            .ok_or(NvStatus::INVALID_ARGUMENT)?;
        for (dest, source) in unsafe { &mut buffer.storage_mut()[start..end] }
            .iter_mut()
            .zip(bytes)
        {
            *dest = core::hint::black_box(*source);
        }
        Ok(())
    }
}
