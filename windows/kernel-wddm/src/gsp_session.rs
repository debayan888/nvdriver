//! NonPagedPool live GSP-RM DMA session (`cmdq`/`msgq`/Radix3/WPR2/LibOS3/Crashcat)
//! for `DxgkDdiStartDevice` boot, live RPC forwarding, and `StopDevice`/`RemoveDevice` teardown.

use crate::dma::{DmaAllocation, DEFAULT_DMA_MAX_PHYS};
use crate::firmware::load_driver_store_gsp;
use crate::nt::{ExAllocatePool2, ExFreePoolWithTag, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED};
use crate::pci::MappedBar0;
use core::mem::size_of;
use nv_win_abi::NvStatus;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::fsp;
use nv_win_core::gpu::ga10x_gsp::build_libos3_args;
use nv_win_core::gpu::gsp_live::{ConfidentialComputeState, GspLiveQueue, LibosLogCursor};
use nv_win_core::gpu::gsp_rpc::{
    BootPhase, GspStaticConfigInfo, GspSystemInfo, GspUnlockRegistryConfig, MSG_PAGE_BYTES,
};
use nv_win_core::gpu::gsp_transport::{
    boot_gb202_fsp_and_gsp_rm, Gb202BootConfig, GspBootHost, RingIndices,
};
use nv_win_core::gpu::{MmioAccess, ProbedIdentity};
use nv_win_core::rmapi::{dispatch_escape_with_gsp, GspRingForwarder, RmServer};

/// Number of 4 KiB pages per GSP command/message queue ring (16 pages = 64 KiB).
const GSP_RING_PAGES: u32 = 16;
const GSP_RING_BYTES: usize = (GSP_RING_PAGES as usize) * MSG_PAGE_BYTES;
const GSP_LOG_BYTES: usize = 0x1_0000;

/// Live kernel-mode BAR0 `GspBootHost` adapter.
struct LiveBar0BootHost<'a> {
    bar0: &'a mut MappedBar0,
}

impl MmioAccess for LiveBar0BootHost<'_> {
    fn read32(&self, offset: u32) -> u32 {
        self.bar0.read32(offset)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.bar0.write32(offset, value);
    }
}

impl GspBootHost for LiveBar0BootHost<'_> {
    fn step_device(&mut self, _cmdq_ring: &[u8], _msgq_ring: &mut [u8]) {
        // On real silicon, GSP-RM executes asynchronously on the RISC-V core;
        // issue a single MMIO read barrier to flush posted PCIe writes.
        let _ = self.bar0.read32(0x0);
    }
}

/// NonPagedPool-allocated coherent DMA state for an active GSP-RM session.
/// Kept strictly off the kernel stack to preserve `largest_stack <= 1024`.
pub struct GspRuntimeSession {
    pub ready: bool,
    pub indices: RingIndices,
    pub live_queue: GspLiveQueue,
    pub log_cursor: LibosLogCursor,
    pub cc_state: ConfidentialComputeState,
    pub static_info: GspStaticConfigInfo,
    pub cmdq_dma: Option<DmaAllocation>,
    pub msgq_dma: Option<DmaAllocation>,
    pub radix3_dma: Option<DmaAllocation>,
    pub wpr_meta_dma: Option<DmaAllocation>,
    pub libos_args_dma: Option<DmaAllocation>,
    pub fmc_args_dma: Option<DmaAllocation>,
    pub sysmem_flush_dma: Option<DmaAllocation>,
    pub log_init_dma: Option<DmaAllocation>,
    pub log_intr_dma: Option<DmaAllocation>,
    pub log_rm_dma: Option<DmaAllocation>,
    pub crash_report_dma: Option<DmaAllocation>,
    pub boot_cfg: Gb202BootConfig,
    pub scratch: [u8; MSG_PAGE_BYTES],
}

impl GspRuntimeSession {
    /// Allocates and zero-initializes a `GspRuntimeSession` in NonPagedPool.
    #[inline(never)]
    /// # Safety
    /// Call at PASSIVE_LEVEL with the native pool APIs available. The returned
    /// pointer, when non-null, must have a single owner and be passed once to
    /// `destroy` after all users and GPU DMA have been quiesced.
    pub unsafe fn alloc_uninit() -> *mut Self {
        let raw =
            unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, size_of::<Self>(), NVWIN_POOL_TAG) };
        if raw.is_null() {
            return core::ptr::null_mut();
        }
        let ptr = raw.cast::<Self>();
        unsafe {
            core::ptr::write_bytes(ptr, 0, 1);
            (*ptr).indices = RingIndices::new(GSP_RING_PAGES);
            (*ptr).live_queue = GspLiveQueue::new(GSP_RING_PAGES);
            (*ptr).log_cursor = LibosLogCursor::new();
            (*ptr).cc_state = ConfidentialComputeState::new();
            (*ptr).static_info = GspStaticConfigInfo::default();
        }
        ptr
    }

    /// Releases all coherent DMA buffers owned by this session.
    #[inline(never)]
    pub fn release_dma(&mut self) {
        self.ready = false;
        self.indices.phase = BootPhase::Reset;
        if let Some(mut d) = self.cmdq_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.msgq_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.radix3_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.wpr_meta_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.libos_args_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.fmc_args_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.sysmem_flush_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.log_init_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.log_intr_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.log_rm_dma.take() {
            d.free();
        }
        if let Some(mut d) = self.crash_report_dma.take() {
            d.free();
        }
    }

    /// Destroys a NonPagedPool `GspRuntimeSession` pointer safely.
    #[inline(never)]
    /// # Safety
    /// `ptr` must be null or a live allocation returned by `alloc_uninit`, with
    /// exclusive ownership and no outstanding borrows. Call at PASSIVE_LEVEL
    /// after GPU DMA/interrupt/queue access has ceased; do not free it twice.
    pub unsafe fn destroy(ptr: *mut Self) {
        if !ptr.is_null() {
            unsafe {
                (*ptr).release_dma();
                ExFreePoolWithTag(ptr.cast(), NVWIN_POOL_TAG);
            }
        }
    }

    /// Attempts preparation for the GB202/FSP backend. The current single-file
    /// provisioner cannot supply the separate ELF32 FMC and ELF64 GSP artifacts;
    /// see analysis/gsp-payload-and-dma.md for the remaining live integration gaps.
    ///
    /// Unsupported families are rejected before firmware loading, CC probing or
    /// new DMA allocation. The caller must propagate failure rather than treat
    /// the local RM model as successful hardware initialization.
    ///
    /// # Safety
    /// The caller must own this adapter exclusively in a system thread at
    /// PASSIVE_LEVEL with special kernel APCs enabled, and
    /// must have quiesced any previous GPU DMA before releasing/replacing buffers.
    #[inline(never)]
    pub unsafe fn try_start_live(
        &mut self,
        bar0: &mut MappedBar0,
        identity: ProbedIdentity,
        fb_size: u64,
    ) -> Result<(), NvStatus> {
        self.release_dma();

        // Ada and other families have no connected live backend yet. Reject
        // them before touching hardware or allocating boot resources.
        if identity.gsp_firmware.is_none() || identity.arch_family != ArchFamily::Blackwell2 {
            return Err(NvStatus::NOT_SUPPORTED);
        }

        self.cc_state.probe_hw(bar0)?;

        let fw_buf = match unsafe { load_driver_store_gsp(identity.arch_family) } {
            Ok(b) => b,
            Err(_) => return Err(NvStatus::OBJECT_NOT_FOUND),
        };
        // Validate the required FMC container before acquiring DMA resources.
        // The current loader supplies one artifact; a normal ELF64 GSP image
        // cannot satisfy this ELF32 FMC parser. Keep that failure explicit until
        // separate, verified artifact provisioning is implemented.
        let fmc = fsp::parse_fmc(fw_buf.as_slice()).map_err(|_| NvStatus::INVALID_DATA)?;

        unsafe { self.allocate_boot_dma()? };

        let (
            Some(cmdq),
            Some(msgq),
            Some(radix3),
            Some(wpr_meta),
            Some(libos_args),
            Some(fmc_args),
            Some(sysmem_flush),
            Some(log_init),
            Some(log_intr),
            Some(log_rm),
            Some(crash_report),
        ) = (
            self.cmdq_dma.as_mut(),
            self.msgq_dma.as_mut(),
            self.radix3_dma.as_ref(),
            self.wpr_meta_dma.as_ref(),
            self.libos_args_dma.as_mut(),
            self.fmc_args_dma.as_ref(),
            self.sysmem_flush_dma.as_ref(),
            self.log_init_dma.as_ref(),
            self.log_intr_dma.as_ref(),
            self.log_rm_dma.as_ref(),
            self.crash_report_dma.as_ref(),
        )
        else {
            self.release_dma();
            return Err(NvStatus::INSUFFICIENT_RESOURCES);
        };

        // Populate LibOS3 memory region init arguments into coherent DMA.
        let libos_tbl = build_libos3_args(
            log_init.phys_addr(),
            log_intr.phys_addr(),
            log_rm.phys_addr(),
            GSP_LOG_BYTES as u64,
            cmdq.phys_addr(),
            msgq.phys_addr(),
            GSP_RING_BYTES as u64,
        );
        if libos_tbl
            .write_le_bytes(unsafe { libos_args.as_bytes_mut() })
            .is_err()
        {
            self.release_dma();
            return Err(NvStatus::INVALID_ARGUMENT);
        }

        self.boot_cfg.boot_id = identity.boot_id;
        self.boot_cfg.fb_size = if fb_size != 0 { fb_size } else { 32u64 << 30 };
        self.boot_cfg.sysmem_flush_dma = sysmem_flush.phys_addr();
        self.boot_cfg.fmc_dma = radix3.phys_addr();
        self.boot_cfg.fmc_args_dma = fmc_args.phys_addr();
        self.boot_cfg.wpr_meta_dma = wpr_meta.phys_addr();
        self.boot_cfg.libos_args_dma = libos_args.phys_addr();
        self.boot_cfg.radix3_elf_dma = radix3.phys_addr();
        self.boot_cfg.signature_dma = radix3.phys_addr();
        self.boot_cfg.crash_report_dma = crash_report.phys_addr();
        self.boot_cfg.ring_pages = GSP_RING_PAGES;
        self.boot_cfg.max_poll_iters = 1024;
        self.boot_cfg.confidential_compute = self.cc_state.hw_cc_enabled;
        self.boot_cfg.sys_info = GspSystemInfo::default();
        self.boot_cfg.unlock_cfg = GspUnlockRegistryConfig::default();

        let mut host = LiveBar0BootHost { bar0 };
        let res = boot_gb202_fsp_and_gsp_rm(
            &mut host,
            fw_buf.as_slice(),
            &fmc,
            &self.boot_cfg,
            unsafe { cmdq.as_bytes_mut() },
            unsafe { msgq.as_bytes_mut() },
            &mut self.scratch,
        );
        match res {
            Ok(outcome) => {
                self.indices = outcome.indices;
                self.static_info = outcome.static_info;
                self.ready = true;
                Ok(())
            }
            Err(e) => {
                self.release_dma();
                Err(e)
            }
        }
    }

    /// Keep allocation temporaries separate from the boot/parser stack frame.
    #[inline(never)]
    unsafe fn allocate_boot_dma(&mut self) -> Result<(), NvStatus> {
        // Stop at the first allocation failure and unwind the acquired prefix.
        // No firmware has been launched at this preparation stage.
        macro_rules! allocate_dma {
            ($field:ident, $bytes:expr) => {
                self.$field =
                    unsafe { DmaAllocation::alloc_coherent($bytes, DEFAULT_DMA_MAX_PHYS) };
                if self.$field.is_none() {
                    self.release_dma();
                    return Err(NvStatus::INSUFFICIENT_RESOURCES);
                }
            };
        }
        allocate_dma!(cmdq_dma, GSP_RING_BYTES);
        allocate_dma!(msgq_dma, GSP_RING_BYTES);
        allocate_dma!(radix3_dma, 0x1_0000);
        allocate_dma!(wpr_meta_dma, 0x1000);
        allocate_dma!(libos_args_dma, 0x1000);
        allocate_dma!(fmc_args_dma, 0x1000);
        allocate_dma!(sysmem_flush_dma, 0x1000);
        allocate_dma!(log_init_dma, GSP_LOG_BYTES);
        allocate_dma!(log_intr_dma, GSP_LOG_BYTES);
        allocate_dma!(log_rm_dma, GSP_LOG_BYTES);
        allocate_dma!(crash_report_dma, 0x1000);

        Ok(())
    }

    /// Dispatches a WDDM escape through `RmServer`, forwarding flat RM RPCs to live GSP-RM
    /// whenever `self.ready` is true and both DMA rings are mapped.
    #[inline(never)]
    /// # Safety
    /// Call at PASSIVE_LEVEL with exclusive session, ring and RM-server access.
    /// The BAR must map this adapter and all ring mappings must remain live;
    /// establish the required firmware/queue protocol and synchronization before
    /// setting ready. Do not race stop, reset, DMA release or concurrent dispatch.
    pub unsafe fn dispatch_escape(
        &mut self,
        bar0: &mut MappedBar0,
        rm_server: &mut RmServer,
        identity: Option<ProbedIdentity>,
        buf: &mut [u8],
    ) -> Result<usize, NvStatus> {
        if self.ready
            && let (Some(cmdq), Some(msgq)) = (self.cmdq_dma.as_mut(), self.msgq_dma.as_mut())
        {
            let mut host = LiveBar0BootHost { bar0 };
            let mut fwd = GspRingForwarder {
                host: &mut host,
                indices: &mut self.indices,
                cmdq_ring: unsafe { cmdq.as_bytes_mut() },
                msgq_ring: unsafe { msgq.as_bytes_mut() },
                scratch: &mut self.scratch,
                max_rpc_bytes: MSG_PAGE_BYTES - 0x40,
                max_poll_iters: 1024,
            };
            return dispatch_escape_with_gsp(rm_server, identity, Some(&mut fwd), buf);
        }
        dispatch_escape_with_gsp(rm_server, identity, None, buf)
    }
}
