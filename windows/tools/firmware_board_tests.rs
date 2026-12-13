// Included inside the temporary firmware module so test policies stay private.
#[cfg(test)]
mod board_tests {
    use super::*;
    use crate::{bundle_fixture, nt, tests::*};

    struct Config {
        bytes: [u8; 64],
        status: i32,
        count: u32,
        calls: usize,
    }
    impl Config {
        fn new() -> Self {
            let mut bytes = [0; 64];
            bytes[..4].copy_from_slice(&[0xde, 0x10, 0xa1, 0x28]);
            bytes[8] = 1;
            bytes[11] = 3;
            bytes[44..48].copy_from_slice(&[0x34, 0x12, 0x78, 0x56]);
            Self {
                bytes,
                status: 0,
                count: 64,
                calls: 0,
            }
        }
        fn handle(&mut self) -> Handle {
            core::ptr::from_mut(self).cast()
        }
        fn read(&mut self) -> Result<LaptopBoard, PinError> {
            unsafe { LaptopBoard::read(self.handle(), Some(callback)) }
        }
    }
    unsafe extern "system" fn callback(
        handle: Handle,
        space: u32,
        output: Pvoid,
        offset: u32,
        length: u32,
        count: *mut u32,
    ) -> i32 {
        if handle.is_null()
            || space != 0
            || offset != 0
            || length != 64
            || output.is_null()
            || output as usize % 4 != 0
            || count.is_null()
        {
            return -1;
        }
        let cfg = unsafe { &mut *handle.cast::<Config>() };
        cfg.calls += 1;
        unsafe {
            core::ptr::copy_nonoverlapping(
                cfg.bytes.as_ptr(),
                output.cast(),
                cfg.count.min(64) as usize,
            );
            *count = cfg.count;
        }
        cfg.status
    }

    #[test]
    fn type_zero_layout_and_rejections() {
        for device in [0x28a1u16, 0x28e1] {
            for subclass in [0, 2] {
                for header in [0, 0x80] {
                    let mut cfg = Config::new();
                    cfg.bytes[2..4].copy_from_slice(&device.to_le_bytes());
                    cfg.bytes[10] = subclass;
                    cfg.bytes[14] = header;
                    assert_eq!(
                        cfg.read(),
                        Ok(LaptopBoard {
                            device,
                            subclass,
                            revision: 1,
                            subsystem_vendor: 0x1234,
                            subsystem_device: 0x5678
                        })
                    );
                    assert_eq!(cfg.calls, 1);
                }
            }
        }
        for (i, value) in [(0, 0xff), (2, 0x20), (10, 1), (11, 4), (14, 1), (14, 0x82)] {
            let mut cfg = Config::new();
            cfg.bytes[i] = value;
            assert_eq!(cfg.read(), Err(PinError::UnsupportedBoard));
        }
        for field in [44, 46] {
            for value in [0, 255] {
                let mut cfg = Config::new();
                cfg.bytes[field..field + 2].fill(value);
                assert_eq!(cfg.read(), Err(PinError::UnsupportedBoard));
            }
        }
    }

    #[test]
    fn config_failures_precede_parsing() {
        let mut cfg = Config::new();
        assert_eq!(
            unsafe { LaptopBoard::read(core::ptr::null_mut(), Some(callback)) },
            Err(PinError::MissingCallback)
        );
        assert_eq!(
            unsafe { LaptopBoard::read(cfg.handle(), None) },
            Err(PinError::MissingCallback)
        );
        assert_eq!(cfg.calls, 0);
        for count in (0..64).chain([65, u32::MAX]) {
            cfg.count = count;
            assert_eq!(cfg.read(), Err(PinError::ConfigLength(count)));
        }
        for status in [-1, 1] {
            cfg.status = status;
            assert_eq!(cfg.read(), Err(PinError::ConfigRead(NtStatus(status))));
        }
    }

    fn setup() -> AdaFirmwareBuffers {
        nt::reset();
        bundle_sources();
        assert_eq!(
            unsafe { initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        let owner = unsafe { load_ada_firmware(bundle_names(&leaf_units())) }.unwrap();
        unsafe { release_driver_directory() };
        owner
    }

    #[test]
    fn exact_board_and_single_record_required_before_hashing() {
        let owner = setup();
        let mut cfg = Config::new();
        let board = cfg.read().unwrap();
        let record = (
            board,
            pins(),
            RomPin {
                length: 8192,
                sha256: [1; 32],
            },
        );
        assert_eq!(
            unsafe { owner.match_adapter(cfg.handle(), Some(callback)) }.err(),
            Some(PinError::UnapprovedBoard)
        );
        assert_eq!(
            owner.select(board, &[record, record], |_| panic!()).err(),
            Some(PinError::InvalidPolicy)
        );
        for (i, value) in [
            (2, 0xe1),
            (8, 2),
            (10, 2),
            (44, 1),
            (45, 1),
            (46, 1),
            (47, 1),
        ] {
            let mut cfg = Config::new();
            cfg.bytes[i] = value;
            assert_eq!(
                owner
                    .select(cfg.read().unwrap(), &[record], |_| panic!())
                    .err(),
                Some(PinError::UnapprovedBoard)
            );
        }
        drop(owner);
        nt::clean();
    }

    #[test]
    fn provider_errors_stop_at_each_role_and_allow_retry() {
        use ArtifactRole::*;
        let owner = setup();
        let board = Config::new().read().unwrap();
        let records = [(
            board,
            pins(),
            RomPin {
                length: 8192,
                sha256: [1; 32],
            },
        )];
        for (i, role) in [Gsp, BooterLoad, BooterUnload, RiscvBootloader, Scrubber]
            .into_iter()
            .enumerate()
        {
            for status in [NtStatus::UNSUCCESSFUL, NtStatus(1)] {
                let mut calls = 0;
                let result = owner.select(board, &records, |bytes| {
                    calls += 1;
                    if calls == i + 1 {
                        Err(status)
                    } else {
                        unsafe { file_sha256(bytes) }
                    }
                });
                assert_eq!(result.err(), Some(PinError::Hash(role, status)));
                assert_eq!(calls, i + 1);
                nt::with(|s| assert_eq!((s.opens, s.frees), (5, 0)));
                assert!(owner
                    .select(board, &records, |bytes| unsafe { file_sha256(bytes) })
                    .unwrap()
                    .0
                    .plan(bundle_fixture::fuses(), false)
                    .is_ok());
            }
        }
        drop(owner);
        nt::clean();
        nt::with(|s| assert_eq!((s.opens, s.frees), (5, 5)));
    }

    #[test]
    fn captured_wddm_interface_requires_full_prefix_and_supported_version() {
        use crate::board_interface::DxgkInterface;
        let owner = setup();
        let mut cfg = Config::new();
        let mut interface = DxgkInterface::empty();
        interface.device_handle = cfg.handle();
        interface.dxgk_cb_read_device_space = Some(callback);
        interface.size = core::mem::size_of::<DxgkInterface>() as u32;
        assert_eq!(
            unsafe { interface.match_laptop_firmware(&owner) }.err(),
            Some(PinError::MissingCallback)
        );
        interface.version = nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM3_2;
        interface.size -= 1;
        assert_eq!(
            unsafe { interface.match_laptop_firmware(&owner) }.err(),
            Some(PinError::MissingCallback)
        );
        assert_eq!(cfg.calls, 0);
        interface.size += 1;
        assert_eq!(
            unsafe { interface.match_laptop_firmware(&owner) }.err(),
            Some(PinError::UnapprovedBoard)
        );
        assert_eq!(cfg.calls, 1);
        drop(owner);
        nt::clean();
    }
    include!("rom_fixture.rs");
    struct Adapter {
        cfg: Config,
        image: Vec<u8>,
        reads: usize,
        count: u32,
        status: i32,
    }
    impl Adapter {
        fn new() -> Self {
            let image = executable_fixture();
            Self {
                cfg: Config::new(),
                count: image.len() as u32,
                image,
                reads: 0,
                status: 0,
            }
        }
        fn record(&mut self) -> BoardRecord<'static> {
            (
                self.cfg.read().unwrap(),
                pins(),
                RomPin {
                    length: self.image.len() as u32,
                    sha256: unsafe { file_sha256(&self.image) }.unwrap(),
                },
            )
        }
        fn load<'a>(
            &mut self,
            owner: &'a AdaFirmwareBuffers,
            record: BoardRecord<'static>,
        ) -> Result<LaptopFirmware<'a>, PinError> {
            unsafe {
                owner.match_records(
                    core::ptr::from_mut(self).cast(),
                    Some(read_adapter),
                    &[record],
                    |input| file_sha256(input),
                )
            }
        }
    }
    unsafe extern "system" fn read_adapter(
        handle: Handle,
        space: u32,
        output: Pvoid,
        offset: u32,
        length: u32,
        count: *mut u32,
    ) -> i32 {
        let adapter = unsafe { &mut *handle.cast::<Adapter>() };
        if space == 0 {
            return unsafe { callback(adapter.cfg.handle(), space, output, offset, length, count) };
        }
        if space != 0x52696350
            || offset != 0
            || length as usize != adapter.image.len()
            || output.is_null()
            || count.is_null()
            || adapter.cfg.calls == 0
        {
            return -1;
        }
        adapter.reads += 1;
        unsafe {
            core::ptr::copy_nonoverlapping(
                adapter.image.as_ptr(),
                output.cast(),
                adapter.count.min(length) as usize,
            );
            *count = adapter.count;
        }
        adapter.status
    }

    #[test]
    fn checked_rom_retained_through_fwsec_plan() {
        let owner = setup();
        let mut adapter = Adapter::new();
        let record = adapter.record();
        let matched = adapter.load(&owner, record).unwrap();
        adapter.image.fill(0);
        assert_eq!(matched.fwsec_register(), 0x8241e0);
        use nv_win_core::gpu::ada_wpr::{FramebufferInputs, SysmemBuffers};
        let boot = matched
            .boot_plan(bundle_fixture::fuses(), false, 3)
            .unwrap();
        assert_eq!(boot.adapter(), core::ptr::from_mut(&mut adapter).cast());
        assert_eq!(boot.image_bytes(), 0x500);
        assert!(matched
            .boot_plan(bundle_fixture::fuses(), false, u32::MAX)
            .is_err());
        let artifacts = boot.artifacts();
        let platform = FramebufferInputs {
            fb_size: 6 << 30,
            vga_workspace_offset: None,
            mmu_lock_start: Some(0x17fe7_6543),
            top_reserved_size: 0x20000,
            frts_size: 1 << 20,
            non_wpr_heap_size: 1 << 20,
            wpr_heap_size: 88 << 20,
            vf_partition_count: 0,
            boost_clocks: false,
            paging_config: 0,
        };
        let addresses = SysmemBuffers {
            metadata: 0x60000000,
            page_tables: 0x10000000,
            bootloader: 0x20000000,
            signature: 0x30000000,
            crash_report: 0x40000000,
        };
        let handoff = artifacts.handoff(platform, addresses).unwrap();
        let mut metadata = [0u8; 256];
        handoff.write_metadata(&mut metadata).unwrap();
        let region = handoff.into_frts_region();
        assert!(matched.restore_plan(3).is_ok());
        let plan = boot.frts(&region).unwrap();
        let mut output = [0u8; 0x500];
        assert_eq!(plan.write_image(&mut output).unwrap().signature_index, 2);
        let read64 = |i: usize| u64::from_le_bytes(metadata[i..i + 8].try_into().unwrap());
        let read32 = |i: usize| u64::from(u32::from_le_bytes(output[i..i + 4].try_into().unwrap()));
        assert_eq!(read64(0x98), 0x17fd4_0000);
        assert_eq!(read32(0x220) << 12, read64(0x98));
        assert_eq!(read32(0x224) << 12, read64(0xa0));
        assert_eq!((read32(0x220) + read32(0x224)) << 12, read64(0xa8));
        assert_eq!(read32(0x228), 2);
        assert_eq!(&output[0x300..0x480], &[0x62; 384]);
        assert_eq!(adapter.reads, 1);
        nt::with(|s| assert_eq!((s.allocations, s.frees), (6, 0)));
        drop(matched);
        nt::with(|s| assert_eq!(s.frees, 1));
        drop(owner);
        nt::clean();
    }

    #[test]
    fn policy_and_file_failure_prevent_rom_io() {
        let owner = setup();
        let mut adapter = Adapter::new();
        let record = adapter.record();
        for len in [0, 511, 513, 1048577, 1049088, u32::MAX] {
            let mut invalid = record;
            invalid.2.length = len;
            assert_eq!(
                adapter.load(&owner, invalid).err(),
                Some(PinError::InvalidPolicy)
            );
        }
        let mut invalid = record;
        invalid.2.sha256 = [0; 32];
        assert_eq!(
            adapter.load(&owner, invalid).err(),
            Some(PinError::InvalidPolicy)
        );
        invalid = record;
        invalid.1.scrubber[0] ^= 1;
        assert_eq!(
            adapter.load(&owner, invalid).err(),
            Some(PinError::Mismatch(ArtifactRole::Scrubber))
        );
        assert_eq!(adapter.reads, 0);
        nt::with(|s| {
            assert_eq!(s.allocations, 5);
            s.config.allocation_fail = true;
        });
        assert_eq!(
            adapter.load(&owner, record).err(),
            Some(PinError::RomAllocation)
        );
        assert_eq!(adapter.reads, 0);
        drop(owner);
        nt::clean();
    }

    #[test]
    fn rom_read_and_hash_failures_unwind_and_retry() {
        let owner = setup();
        let mut adapter = Adapter::new();
        let record = adapter.record();
        let n = record.2.length;
        for count in [0, 1, n - 1, n + 1, u32::MAX] {
            adapter.count = count;
            assert_eq!(
                adapter.load(&owner, record).err(),
                Some(PinError::RomLength(count))
            );
        }
        adapter.count = n;
        for status in [-1, 1] {
            adapter.status = status;
            assert_eq!(
                adapter.load(&owner, record).err(),
                Some(PinError::RomRead(NtStatus(status)))
            );
        }
        adapter.status = 0;
        let mut calls = 0;
        let result = unsafe {
            owner.match_records(
                core::ptr::from_mut(&mut adapter).cast(),
                Some(read_adapter),
                &[record],
                |bytes| {
                    calls += 1;
                    if calls == 6 {
                        Err(NtStatus::UNSUCCESSFUL)
                    } else {
                        file_sha256(bytes)
                    }
                },
            )
        };
        assert_eq!(
            result.err(),
            Some(PinError::RomHash(NtStatus::UNSUCCESSFUL))
        );
        *adapter.image.last_mut().unwrap() ^= 1;
        assert_eq!(
            adapter.load(&owner, record).err(),
            Some(PinError::RomMismatch)
        );
        *adapter.image.last_mut().unwrap() ^= 1;
        assert!(adapter.load(&owner, record).is_ok());
        assert_eq!(adapter.reads, 10);
        nt::with(|s| assert_eq!((s.allocations, s.frees), (15, 10)));
        drop(owner);
        nt::clean();
    }

    #[test]
    fn pinned_malformed_rom_or_wrong_engine_still_fails() {
        let owner = setup();
        for (index, value) in [(0, 0), (0x401, 2), (0x424, 1), (0x426, 0)] {
            let mut adapter = Adapter::new();
            let original = adapter.record();
            adapter.image[index] = value;
            assert_eq!(
                adapter.load(&owner, original).err(),
                Some(PinError::RomMismatch)
            );
            let malformed = adapter.record();
            assert!(matches!(
                adapter.load(&owner, malformed),
                Err(PinError::Fwsec(_))
            ));
        }
        nt::with(|s| assert_eq!((s.allocations, s.frees), (13, 8)));
        drop(owner);
        nt::clean();
    }
}
