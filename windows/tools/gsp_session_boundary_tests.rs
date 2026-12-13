// Host-only boundaries around the actual gsp_session.rs and dma.rs modules.
mod fixture;

#[allow(dead_code, non_snake_case)]
mod nt {
    include!("nt_constants.rs");
    use std::alloc::{alloc, dealloc, Layout};
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicUsize, Ordering};
    use std::sync::Mutex;
    pub type Pvoid = *mut core::ffi::c_void;
    pub static POOL_FAIL: AtomicBool = AtomicBool::new(false);
    pub static DMA_FAIL_AT: AtomicIsize = AtomicIsize::new(-1);
    pub static DMA_CALLS: AtomicUsize = AtomicUsize::new(0);
    pub static DMA_FREES: AtomicUsize = AtomicUsize::new(0);
    pub static POOL_FREES: AtomicUsize = AtomicUsize::new(0);
    struct Block {
        address: usize,
        layout: Layout,
        size: usize,
        cache: Option<u32>,
        physical: u64,
    }
    static BLOCKS: Mutex<Vec<Block>> = Mutex::new(Vec::new());

    fn allocate(size: usize, alignment: usize, cache: Option<u32>, physical: u64) -> Pvoid {
        assert!(size < 0x10_0000);
        let layout = Layout::from_size_align(size + 8, alignment).unwrap();
        let pointer = unsafe { alloc(layout) };
        assert!(!pointer.is_null());
        unsafe { core::ptr::write_bytes(pointer, 0xa5, size + 8) };
        BLOCKS.lock().unwrap().push(Block {
            address: pointer as usize,
            layout,
            size,
            cache,
            physical,
        });
        pointer.cast()
    }
    fn release(pointer: Pvoid, size: Option<usize>, cache: Option<u32>) {
        let block = {
            let mut blocks = BLOCKS.lock().unwrap();
            let index = blocks
                .iter()
                .position(|b| b.address == pointer as usize)
                .expect("unknown/double free");
            blocks.remove(index)
        };
        assert_eq!(block.cache, cache);
        if let Some(size) = size {
            assert_eq!(block.size, size);
        }
        for index in block.size..block.size + 8 {
            assert_eq!(
                unsafe { *pointer.cast::<u8>().add(index) },
                0xa5,
                "host guard overwritten"
            );
        }
        unsafe { dealloc(pointer.cast(), block.layout) };
    }
    pub fn counts() -> (usize, usize) {
        let blocks = BLOCKS.lock().unwrap();
        (
            blocks.iter().filter(|b| b.cache.is_none()).count(),
            blocks.iter().filter(|b| b.cache.is_some()).count(),
        )
    }
    pub unsafe extern "system" fn ExAllocatePool2(flags: u64, size: usize, tag: u32) -> Pvoid {
        assert_eq!((flags, tag), (POOL_FLAG_NON_PAGED, NVWIN_POOL_TAG));
        if POOL_FAIL.load(Ordering::SeqCst) {
            return core::ptr::null_mut();
        }
        allocate(size, 16, None, 0)
    }
    pub unsafe extern "system" fn ExFreePoolWithTag(pointer: Pvoid, tag: u32) {
        assert_eq!(tag, NVWIN_POOL_TAG);
        release(pointer, None, None);
        POOL_FREES.fetch_add(1, Ordering::SeqCst);
    }
    pub unsafe extern "system" fn MmAllocateContiguousMemorySpecifyCache(
        size: usize,
        lowest: u64,
        highest: u64,
        boundary: u64,
        cache: u32,
    ) -> Pvoid {
        assert_eq!(
            (lowest, highest, boundary, cache),
            (0, crate::dma::DEFAULT_DMA_MAX_PHYS, 0, MM_CACHED)
        );
        let index = DMA_CALLS.fetch_add(1, Ordering::SeqCst);
        if DMA_FAIL_AT.load(Ordering::SeqCst) == index as isize {
            return core::ptr::null_mut();
        }
        allocate(
            size,
            4096,
            Some(cache),
            0x2_0000_0000 + index as u64 * 0x10_0000,
        )
    }
    pub unsafe extern "system" fn MmGetPhysicalAddress(pointer: Pvoid) -> u64 {
        BLOCKS
            .lock()
            .unwrap()
            .iter()
            .find(|b| b.address == pointer as usize)
            .unwrap()
            .physical
    }
    pub unsafe extern "system" fn MmFreeContiguousMemorySpecifyCache(
        pointer: Pvoid,
        size: usize,
        cache: u32,
    ) {
        release(pointer, Some(size), Some(cache));
        DMA_FREES.fetch_add(1, Ordering::SeqCst);
    }
}

mod pci {
    use nv_win_core::gpu::MmioAccess;
    #[derive(Default)]
    pub struct MappedBar0 {
        pub reads: core::cell::Cell<usize>,
        pub writes: usize,
        pub read_value: u32,
    }
    impl MmioAccess for MappedBar0 {
        fn read32(&self, _: u32) -> u32 {
            self.reads.set(self.reads.get() + 1);
            self.read_value
        }
        fn write32(&mut self, _: u32, _: u32) {
            self.writes += 1;
        }
    }
}

mod firmware {
    use nv_win_abi::NtStatus;
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use std::sync::atomic::{AtomicUsize, Ordering};
    pub static MODE: AtomicUsize = AtomicUsize::new(0);
    pub static LOADS: AtomicUsize = AtomicUsize::new(0);
    pub struct FirmwareBuffer(Vec<u8>);
    impl FirmwareBuffer {
        pub fn as_slice(&self) -> &[u8] {
            &self.0
        }
    }
    pub unsafe fn load_driver_store_gsp(_: ArchFamily) -> Result<FirmwareBuffer, NtStatus> {
        LOADS.fetch_add(1, Ordering::SeqCst);
        match MODE.load(Ordering::SeqCst) {
            0 => Err(NtStatus::NO_SUCH_DEVICE),
            1 => Ok(FirmwareBuffer(crate::fixture::build(
                &[0x5a; 33],
                &[0xa5; 64],
                b"fixture\0",
                ".fwsignature_gb20x",
            ))),
            _ => Ok(FirmwareBuffer(fmc())),
        }
    }
    // Structurally valid, synthetic ELF32 FMC. It is not authenticated firmware.
    fn fmc() -> Vec<u8> {
        let mut names = vec![0];
        let mut offsets = Vec::new();
        for name in ["image", "hash", "publickey", "signature", ".shstrtab"] {
            offsets.push(names.len() as u32);
            names.extend_from_slice(name.as_bytes());
            names.push(0);
        }
        let data = [vec![1; 64], vec![2; 48], vec![3; 97], vec![4; 96], names];
        let mut elf = vec![0; 52];
        elf[..7].copy_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1]);
        let mut extents = Vec::new();
        for bytes in &data {
            extents.push((elf.len() as u32, bytes.len() as u32));
            elf.extend_from_slice(bytes);
        }
        let table = elf.len() as u32;
        elf[32..36].copy_from_slice(&table.to_le_bytes());
        elf[46..48].copy_from_slice(&40_u16.to_le_bytes());
        elf[48..50].copy_from_slice(&6_u16.to_le_bytes());
        elf[50..52].copy_from_slice(&5_u16.to_le_bytes());
        elf.extend_from_slice(&[0; 40]);
        for i in 0..5 {
            let mut header = [0; 40];
            header[..4].copy_from_slice(&offsets[i].to_le_bytes());
            header[16..20].copy_from_slice(&extents[i].0.to_le_bytes());
            header[20..24].copy_from_slice(&extents[i].1.to_le_bytes());
            elf.extend_from_slice(&header);
        }
        assert!(nv_win_core::gpu::fsp::parse_fmc(&elf).is_ok());
        elf
    }
}

#[cfg(test)]
mod tests {
    use super::{firmware, gsp_session::GspRuntimeSession, nt, pci::MappedBar0};
    use nv_win_abi::NvStatus;
    use nv_win_core::gpu::{
        chip_arch::{ArchFamily, BootId},
        gsp_boot::{driver_store_gsp_filename, DEFAULT_GSP_ABI},
        gsp_rpc::BootPhase,
        ProbedIdentity,
    };
    use std::sync::atomic::Ordering;
    fn reset() {
        assert_eq!(nt::counts(), (0, 0));
        nt::POOL_FAIL.store(false, Ordering::SeqCst);
        nt::DMA_FAIL_AT.store(-1, Ordering::SeqCst);
        nt::DMA_CALLS.store(0, Ordering::SeqCst);
        nt::DMA_FREES.store(0, Ordering::SeqCst);
        nt::POOL_FREES.store(0, Ordering::SeqCst);
        firmware::MODE.store(0, Ordering::SeqCst);
        firmware::LOADS.store(0, Ordering::SeqCst);
    }
    fn identity(family: ArchFamily) -> ProbedIdentity {
        let arch = match family {
            ArchFamily::Turing => 0x160,
            ArchFamily::Ampere => 0x170,
            ArchFamily::Ada => 0x190,
            _ => 0x1b0,
        };
        ProbedIdentity {
            boot0: 0,
            boot42: arch << 20,
            boot_id: BootId::decode(0, arch << 20),
            arch_family: family,
            gsp_abi: DEFAULT_GSP_ABI,
            gsp_firmware: driver_store_gsp_filename(family),
        }
    }
    fn cleared(session: &GspRuntimeSession) {
        assert!(!session.ready);
        assert_eq!(session.indices.phase, BootPhase::Reset);
        assert!([
            session.cmdq_dma.is_none(),
            session.msgq_dma.is_none(),
            session.radix3_dma.is_none(),
            session.wpr_meta_dma.is_none(),
            session.libos_args_dma.is_none(),
            session.fmc_args_dma.is_none(),
            session.sysmem_flush_dma.is_none(),
            session.log_init_dma.is_none(),
            session.log_intr_dma.is_none(),
            session.log_rm_dma.is_none(),
            session.crash_report_dma.is_none()
        ]
        .into_iter()
        .all(|v| v));
        assert_eq!(nt::counts(), (1, 0));
    }
    #[test]
    fn session_pool_failure_and_null_destroy_do_not_acquire_resources() {
        reset();
        nt::POOL_FAIL.store(true, Ordering::SeqCst);
        assert!(unsafe { GspRuntimeSession::alloc_uninit() }.is_null());
        unsafe { GspRuntimeSession::destroy(core::ptr::null_mut()) };
        assert_eq!(nt::counts(), (0, 0));
        assert_eq!(nt::POOL_FREES.load(Ordering::SeqCst), 0);
    }
    #[test]
    fn ada_and_other_unsupported_inputs_do_not_touch_firmware_dma_or_mmio() {
        reset();
        let pointer = unsafe { GspRuntimeSession::alloc_uninit() };
        assert!(!pointer.is_null());
        let session = unsafe { &mut *pointer };
        let mut bar = MappedBar0::default();
        for family in [ArchFamily::Turing, ArchFamily::Ampere, ArchFamily::Ada] {
            assert_eq!(
                unsafe { session.try_start_live(&mut bar, identity(family), 6 << 30) },
                Err(NvStatus::NOT_SUPPORTED)
            );
            cleared(session);
        }
        let mut missing = identity(ArchFamily::Blackwell2);
        missing.gsp_firmware = None;
        assert_eq!(
            unsafe { session.try_start_live(&mut bar, missing, 6 << 30) },
            Err(NvStatus::NOT_SUPPORTED)
        );
        assert_eq!((bar.reads.get(), bar.writes), (0, 0));
        assert_eq!(firmware::LOADS.load(Ordering::SeqCst), 0);
        assert_eq!(nt::DMA_CALLS.load(Ordering::SeqCst), 0);
        unsafe { GspRuntimeSession::destroy(pointer) };
        assert_eq!(nt::counts(), (0, 0));
    }
    #[test]
    fn missing_and_incompatible_containers_fail_before_dma_and_allow_retry() {
        reset();
        let pointer = unsafe { GspRuntimeSession::alloc_uninit() };
        assert!(!pointer.is_null());
        let session = unsafe { &mut *pointer };
        let mut bar = MappedBar0::default();
        assert_eq!(
            unsafe { session.try_start_live(&mut bar, identity(ArchFamily::Blackwell2), 32 << 30) },
            Err(NvStatus::OBJECT_NOT_FOUND)
        );
        cleared(session);
        firmware::MODE.store(1, Ordering::SeqCst);
        assert_eq!(
            unsafe { session.try_start_live(&mut bar, identity(ArchFamily::Blackwell2), 32 << 30) },
            Err(NvStatus::INVALID_DATA)
        );
        cleared(session);
        assert_eq!(nt::DMA_CALLS.load(Ordering::SeqCst), 0);
        assert_eq!(firmware::LOADS.load(Ordering::SeqCst), 2);
        assert_eq!(bar.writes, 0);
        unsafe { GspRuntimeSession::destroy(pointer) };
        assert_eq!(nt::counts(), (0, 0));
    }
    #[test]
    fn mmio_probe_failure_is_propagated_before_firmware_or_dma_acquisition() {
        reset();
        let pointer = unsafe { GspRuntimeSession::alloc_uninit() };
        assert!(!pointer.is_null());
        let session = unsafe { &mut *pointer };
        let mut bar = MappedBar0 {
            read_value: u32::MAX,
            ..Default::default()
        };
        assert_eq!(
            unsafe { session.try_start_live(&mut bar, identity(ArchFamily::Blackwell2), 32 << 30) },
            Err(NvStatus::INSUFFICIENT_RESOURCES)
        );
        cleared(session);
        assert_eq!((bar.reads.get(), bar.writes), (1, 0));
        assert_eq!(firmware::LOADS.load(Ordering::SeqCst), 0);
        assert_eq!(nt::DMA_CALLS.load(Ordering::SeqCst), 0);
        unsafe { GspRuntimeSession::destroy(pointer) };
        assert_eq!(nt::counts(), (0, 0));
    }

    #[test]
    fn every_dma_allocation_failure_unwinds_the_acquired_prefix_and_allows_retry() {
        reset();
        let pointer = unsafe { GspRuntimeSession::alloc_uninit() };
        assert!(!pointer.is_null());
        let session = unsafe { &mut *pointer };
        let mut bar = MappedBar0::default();
        firmware::MODE.store(2, Ordering::SeqCst);
        for failure in 0..11 {
            nt::DMA_FAIL_AT.store(failure, Ordering::SeqCst);
            nt::DMA_CALLS.store(0, Ordering::SeqCst);
            nt::DMA_FREES.store(0, Ordering::SeqCst);
            assert_eq!(
                unsafe {
                    session.try_start_live(&mut bar, identity(ArchFamily::Blackwell2), 32 << 30)
                },
                Err(NvStatus::INSUFFICIENT_RESOURCES)
            );
            cleared(session);
            assert_eq!(nt::DMA_CALLS.load(Ordering::SeqCst), failure as usize + 1);
            assert_eq!(nt::DMA_FREES.load(Ordering::SeqCst), failure as usize);
            assert_eq!(bar.writes, 0);
        }
        nt::DMA_FAIL_AT.store(-1, Ordering::SeqCst);
        nt::DMA_CALLS.store(0, Ordering::SeqCst);
        nt::DMA_FREES.store(0, Ordering::SeqCst);
        // ELF32 satisfies FMC but not the later ELF64 GSP parser. It must not
        // become a false "ready" session, leak allocations or program MMIO.
        assert_eq!(
            unsafe { session.try_start_live(&mut bar, identity(ArchFamily::Blackwell2), 32 << 30) },
            Err(NvStatus::INVALID_DATA)
        );
        cleared(session);
        assert_eq!(nt::DMA_CALLS.load(Ordering::SeqCst), 11);
        assert_eq!(nt::DMA_FREES.load(Ordering::SeqCst), 11);
        assert_eq!(bar.writes, 0);
        session.release_dma();
        cleared(session);
        unsafe { GspRuntimeSession::destroy(pointer) };
        assert_eq!(nt::counts(), (0, 0));
        assert_eq!(nt::POOL_FREES.load(Ordering::SeqCst), 1);
    }
}
