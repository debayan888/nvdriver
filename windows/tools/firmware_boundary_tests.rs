// Host-only NT boundaries. Real firmware.rs and lifecycle bodies are included by
// check_firmware_boundary.py; no file/device or Windows service is opened.
#[allow(non_snake_case, dead_code)]
mod nt {
    include!("nt_data.rs");
    use std::alloc::{alloc, dealloc, Layout};
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    #[repr(C)]
    pub struct DriverObject {
        _opaque: [u8; 0],
    }
    const DIR: usize = 0xd1;
    const FILE: usize = 0xf1;
    #[derive(Clone)]
    pub struct Config {
        pub open_fail_at: Option<usize>,
        pub allocation_fail_at: Option<usize>,
        pub read_fail_at: Option<usize>,
        pub eof_override_at: Option<(usize, i64)>,
        pub use_file_sizes: bool,
        pub directory_status: i32,
        pub null_directory: bool,
        pub open_status: i32,
        pub open_io_status: i32,
        pub null_file: bool,
        pub query_status: i32,
        pub query_io_status: i32,
        pub query_bytes: usize,
        pub eof: i64,
        pub is_directory: u8,
        pub allocation_fail: bool,
        pub read_status: i32,
        pub read_io_status: i32,
        pub read_bytes: usize,
        pub read_information: usize,
    }
    impl Default for Config {
        fn default() -> Self {
            Self {
                open_fail_at: None,
                allocation_fail_at: None,
                read_fail_at: None,
                eof_override_at: None,
                use_file_sizes: false,
                directory_status: 0,
                null_directory: false,
                open_status: 0,
                open_io_status: 0,
                null_file: false,
                query_status: 0,
                query_io_status: 0,
                query_bytes: 24,
                eof: 257,
                is_directory: 0,
                allocation_fail: false,
                read_status: 0,
                read_io_status: 0,
                read_bytes: 257,
                read_information: 257,
            }
        }
    }
    pub struct State {
        pub sources: BTreeMap<String, Vec<u8>>,
        pub config: Config,
        pub source: Vec<u8>,
        pub directory_open: bool,
        pub file_open: bool,
        pub directory_calls: usize,
        pub directory_closes: usize,
        pub opens: usize,
        pub closes: usize,
        pub queries: usize,
        pub reads: usize,
        pub allocations: usize,
        pub frees: usize,
        pub mini_calls: usize,
        pub mini_status: i32,
        pub admin_destroy: usize,
        pub names: Vec<(usize, String)>,
        pool: BTreeMap<usize, (Layout, usize)>,
    }
    static STATE: Mutex<Option<State>> = Mutex::new(None);
    pub fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
        f(STATE.lock().unwrap().as_mut().unwrap())
    }
    pub fn reset() {
        let mut state = STATE.lock().unwrap();
        if let Some(old) = state.as_ref() {
            assert!(!old.directory_open && !old.file_open && old.pool.is_empty());
        }
        *state = Some(State {
            sources: BTreeMap::new(),
            config: Config::default(),
            source: (0..257).map(|i| (i * 37) as u8).collect(),
            directory_open: false,
            file_open: false,
            directory_calls: 0,
            directory_closes: 0,
            opens: 0,
            closes: 0,
            queries: 0,
            reads: 0,
            allocations: 0,
            frees: 0,
            mini_calls: 0,
            mini_status: 0,
            admin_destroy: 0,
            names: Vec::new(),
            pool: BTreeMap::new(),
        });
    }
    pub fn clean() {
        with(|s| assert!(!s.file_open && s.pool.is_empty()));
    }
    pub unsafe extern "system" fn IoGetDriverDirectory(
        object: *mut DriverObject,
        kind: u32,
        flags: u32,
        output: *mut Handle,
    ) -> i32 {
        assert!(!object.is_null());
        assert_eq!((kind, flags), (DRIVER_DIRECTORY_IMAGE, 0));
        with(|s| {
            s.directory_calls += 1;
            if s.config.directory_status < 0 {
                return s.config.directory_status;
            }
            if !s.config.null_directory {
                assert!(!s.directory_open);
                s.directory_open = true;
                unsafe { *output = DIR as Handle };
            }
            0
        })
    }
    pub unsafe extern "system" fn ZwCreateFile(
        output: *mut Handle,
        access: u32,
        attributes: *mut ObjectAttributes,
        iosb: *mut IoStatusBlock,
        allocation_size: *const i64,
        file_attributes: u32,
        share: u32,
        disposition: u32,
        options: u32,
        ea: Pvoid,
        ea_length: u32,
    ) -> i32 {
        assert_eq!(
            (
                access,
                file_attributes,
                share,
                disposition,
                options,
                ea_length
            ),
            (
                GENERIC_READ,
                FILE_ATTRIBUTE_NORMAL,
                FILE_SHARE_READ,
                FILE_OPEN,
                FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE,
                0
            )
        );
        assert!(allocation_size.is_null() && ea.is_null());
        let a = unsafe { &*attributes };
        assert_eq!(a.length as usize, core::mem::size_of::<ObjectAttributes>());
        assert_eq!(a.attributes, OBJ_CASE_INSENSITIVE | OBJ_KERNEL_HANDLE);
        assert!(a.security_descriptor.is_null() && a.security_quality_of_service.is_null());
        let name = unsafe { &*a.object_name };
        assert_eq!(name.length % 2, 0);
        let name = String::from_utf16(unsafe {
            core::slice::from_raw_parts(name.buffer, name.length as usize / 2)
        })
        .unwrap();
        with(|s| {
            assert!(!s.file_open);
            if !a.root_directory.is_null() {
                assert_eq!(a.root_directory as usize, DIR);
                assert!(s.directory_open);
                assert!(!name.contains('\\'));
            }
            if let Some(source) = s.sources.get(&name) {
                s.source = source.clone();
            }
            s.names.push((a.root_directory as usize, name));
            s.opens += 1;
            if s.config.open_fail_at == Some(s.opens) {
                return nv_win_abi::NtStatus::NO_SUCH_DEVICE.raw();
            }
            if s.config.open_status < 0 {
                return s.config.open_status;
            }
            unsafe {
                (*iosb).status = s.config.open_io_status;
                (*iosb).information = 1
            };
            if !s.config.null_file {
                s.file_open = true;
                unsafe { *output = FILE as Handle };
            }
            0
        })
    }
    pub unsafe extern "system" fn ZwQueryInformationFile(
        handle: Handle,
        iosb: *mut IoStatusBlock,
        information: Pvoid,
        length: u32,
        kind: u32,
    ) -> i32 {
        assert_eq!(
            (handle as usize, kind, length as usize),
            (
                FILE,
                FILE_STANDARD_INFORMATION_CLASS,
                core::mem::size_of::<FileStandardInformation>()
            )
        );
        with(|s| {
            assert!(s.file_open);
            s.queries += 1;
            let mut eof = if s.config.use_file_sizes {
                s.source.len() as i64
            } else {
                s.config.eof
            };
            if let Some((at, value)) = s.config.eof_override_at {
                if at == s.queries {
                    eof = value;
                }
            }
            unsafe {
                *information.cast::<FileStandardInformation>() = FileStandardInformation {
                    allocation_size: eof,
                    end_of_file: eof,
                    number_of_links: 1,
                    delete_pending: 0,
                    directory: s.config.is_directory,
                    _pad: [0; 2],
                };
                (*iosb).status = s.config.query_io_status;
                (*iosb).information = s.config.query_bytes;
            }
            s.config.query_status
        })
    }
    pub unsafe extern "system" fn ExAllocatePool2(flags: u64, size: usize, tag: u32) -> Pvoid {
        assert_eq!((flags, tag), (POOL_FLAG_NON_PAGED, NVWIN_POOL_TAG));
        with(|s| {
            s.allocations += 1;
            // Keep adversarial metadata tests bounded even if the tested budget
            // guard regresses: record the request and simulate allocation failure.
            if size > 0x10000 {
                return core::ptr::null_mut();
            }
            if s.config.allocation_fail || s.config.allocation_fail_at == Some(s.allocations) {
                return core::ptr::null_mut();
            }
            let layout = Layout::from_size_align(size + 8, 16).unwrap();
            let pointer = unsafe { alloc(layout) };
            assert!(!pointer.is_null());
            unsafe { core::ptr::write_bytes(pointer, 0xa5, size + 8) };
            assert!(s.pool.insert(pointer as usize, (layout, size)).is_none());
            pointer.cast()
        })
    }
    pub unsafe extern "system" fn ExFreePoolWithTag(pointer: Pvoid, tag: u32) {
        assert_eq!(tag, NVWIN_POOL_TAG);
        with(|s| {
            let (layout, size) = s
                .pool
                .remove(&(pointer as usize))
                .expect("unknown/double pool free");
            for i in size..size + 8 {
                assert_eq!(unsafe { *pointer.cast::<u8>().add(i) }, 0xa5);
            }
            unsafe { dealloc(pointer.cast(), layout) };
            s.frees += 1;
        });
    }
    pub unsafe extern "system" fn ZwReadFile(
        handle: Handle,
        event: Handle,
        apc: Pvoid,
        context: Pvoid,
        iosb: *mut IoStatusBlock,
        buffer: Pvoid,
        length: u32,
        offset: *const i64,
        key: *const u32,
    ) -> i32 {
        assert_eq!(handle as usize, FILE);
        assert!(event.is_null() && apc.is_null() && context.is_null() && key.is_null());
        assert_eq!(unsafe { *offset }, 0);
        with(|s| {
            assert!(s.file_open);
            s.reads += 1;
            let (_, size) = s.pool.get(&(buffer as usize)).unwrap();
            let size = *size;
            assert_eq!(length as usize, size);
            let count = if s.config.use_file_sizes {
                size.min(s.source.len())
            } else {
                s.config.read_bytes.min(size).min(s.source.len())
            };
            unsafe {
                core::ptr::copy_nonoverlapping(s.source.as_ptr(), buffer.cast(), count);
                (*iosb).status = s.config.read_io_status;
                (*iosb).information = if s.config.use_file_sizes {
                    count
                } else {
                    s.config.read_information
                };
            }
            if s.config.read_fail_at == Some(s.reads) {
                return nv_win_abi::NtStatus::NO_SUCH_DEVICE.raw();
            }
            s.config.read_status
        })
    }
    pub unsafe extern "system" fn ZwClose(handle: Handle) -> i32 {
        with(|s| match handle as usize {
            DIR => {
                assert!(s.directory_open && !s.file_open);
                s.directory_open = false;
                s.directory_closes += 1;
            }
            FILE => {
                assert!(s.file_open);
                s.file_open = false;
                s.closes += 1;
            }
            _ => panic!("unknown handle"),
        });
        0
    }
    pub unsafe extern "system" fn RtlInitUnicodeString(
        output: *mut UnicodeString,
        source: *const u16,
    ) {
        let mut length = 0;
        while unsafe { *source.add(length) } != 0 {
            length += 1;
            assert!(length < 512);
        }
        unsafe {
            *output = UnicodeString {
                length: (length * 2) as u16,
                maximum_length: ((length + 1) * 2) as u16,
                buffer: source.cast_mut(),
            }
        };
    }
}

use dxgk::initialize_miniport_driver;
use nt::{DriverObject, NtStatusRaw, UnicodeString};
mod dxgk {
    pub unsafe fn initialize_miniport_driver(
        _: *mut super::nt::DriverObject,
        _: *const super::nt::UnicodeString,
    ) -> nv_win_abi::NtStatus {
        super::nt::with(|s| {
            s.mini_calls += 1;
            nv_win_abi::NtStatus(s.mini_status)
        })
    }
}
unsafe fn destroy_admin_device() {
    nt::with(|s| s.admin_destroy += 1);
}
include!("lifecycle.rs");
#[path = "support/ada_artifacts.rs"]
#[allow(dead_code)] // The shared fixture also exposes bytes() to core tests.
mod bundle_fixture;

#[cfg(test)]
mod tests {
    use super::{bundle_fixture, dxgk_ddi_unload, firmware, nt, DriverEntry};
    use nv_win_abi::NtStatus;
    use nv_win_core::gpu::ada_artifacts::ArtifactRole;
    use nv_win_core::gpu::chip_arch::ArchFamily;
    pub(crate) fn object() -> *mut nt::DriverObject {
        core::ptr::dangling_mut()
    }
    fn load() -> Result<firmware::FirmwareBuffer, NtStatus> {
        let name: Vec<u16> = "\\SystemRoot\\fixture.bin\0".encode_utf16().collect();
        let mut string = nt::UnicodeString::empty();
        unsafe {
            nt::RtlInitUnicodeString(&mut string, name.as_ptr());
            firmware::load_firmware_file(&mut string)
        }
    }
    pub(crate) fn leaf_units() -> [Vec<u16>; 5] {
        [
            "ada-gsp.bin",
            "ada-load.bin",
            "ada-unload.bin",
            "ada-riscv.bin",
            "ada-scrub.bin",
        ]
        .map(|name| name.encode_utf16().collect())
    }
    pub(crate) fn bundle_names(names: &[Vec<u16>; 5]) -> firmware::AdaFirmwareNames<'_> {
        firmware::AdaFirmwareNames {
            gsp: firmware::FirmwareName::new(&names[0]).unwrap(),
            booter_load: firmware::FirmwareName::new(&names[1]).unwrap(),
            booter_unload: firmware::FirmwareName::new(&names[2]).unwrap(),
            riscv_bootloader: firmware::FirmwareName::new(&names[3]).unwrap(),
            scrubber: firmware::FirmwareName::new(&names[4]).unwrap(),
        }
    }
    fn digest(input: &[u8]) -> [u8; 32] {
        unsafe { firmware::file_sha256(input) }.unwrap()
    }
    pub(crate) fn pins() -> firmware::AdaReleasePins<'static> {
        let b = bundle_fixture::Bundle::new();
        firmware::AdaReleasePins {
            release: "620.85.02",
            gsp: digest(&b.gsp),
            booter_load: digest(&b.booter_load),
            booter_unload: digest(&b.booter_unload),
            riscv_bootloader: digest(&b.riscv_bootloader),
            scrubber: digest(&b.scrubber),
        }
    }
    fn pinned(owner: &firmware::AdaFirmwareBuffers) -> firmware::PinnedFirmware<'_> {
        unsafe { owner.match_release(&pins()) }.unwrap()
    }
    #[test]
    fn sha256_known_answer() {
        assert_eq!(
            digest(b"abc"),
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
                0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
                0xf2, 0x00, 0x15, 0xad
            ]
        );
    }
    #[test]
    fn reject_swapped_booters_and_changed_files() {
        use ArtifactRole::*;
        nt::reset();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        let expected = pins();
        for (i, role) in [
            Gsp,
            BooterLoad,
            BooterUnload,
            RiscvBootloader,
            Scrubber,
            BooterLoad,
        ]
        .into_iter()
        .enumerate()
        {
            bundle_sources();
            let mut names = leaf_units();
            if i == 5 {
                names.swap(1, 2);
            } else {
                let name = String::from_utf16(&names[i]).unwrap();
                nt::with(|s| *s.sources.get_mut(&name).unwrap().last_mut().unwrap() ^= 1);
            }
            let owner = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }.unwrap();
            assert_eq!(
                unsafe { owner.match_release(&expected) }.err(),
                Some(firmware::PinError::Mismatch(role))
            );
            drop(owner);
        }
        unsafe { firmware::release_driver_directory() };
        nt::clean();
        nt::with(|s| assert_eq!((s.allocations, s.frees), (30, 30)));
    }
    #[test]
    fn invalid_policy_and_retry_without_reopening() {
        nt::reset();
        bundle_sources();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        let owner = unsafe { firmware::load_ada_firmware(bundle_names(&leaf_units())) }.unwrap();
        unsafe { firmware::release_driver_directory() };
        let good = pins();
        for policy in [
            firmware::AdaReleasePins {
                release: "",
                ..good
            },
            firmware::AdaReleasePins {
                release: "bad\0version",
                ..good
            },
            firmware::AdaReleasePins {
                scrubber: [0; 32],
                ..good
            },
            firmware::AdaReleasePins {
                booter_unload: good.booter_load,
                ..good
            },
        ] {
            assert_eq!(
                unsafe { owner.match_release(&policy) }.err(),
                Some(firmware::PinError::InvalidPolicy)
            );
        }
        nt::with(|s| s.sources.clear());
        assert!(pinned(&owner).plan(bundle_fixture::fuses(), false).is_ok());
        drop(owner);
        nt::clean();
        nt::with(|s| assert_eq!((s.opens, s.frees), (5, 5)));
    }
    pub(crate) fn bundle_sources() {
        let b = bundle_fixture::Bundle::new();
        nt::with(|s| {
            s.config.use_file_sizes = true;
            for (name, bytes) in [
                "ada-gsp.bin",
                "ada-load.bin",
                "ada-unload.bin",
                "ada-riscv.bin",
                "ada-scrub.bin",
            ]
            .into_iter()
            .zip([
                b.gsp,
                b.booter_load,
                b.booter_unload,
                b.riscv_bootloader,
                b.scrubber,
            ]) {
                s.sources.insert(name.into(), bytes);
            }
        });
    }
    #[test]
    fn complete_file_owns_its_bytes_after_the_file_handle_is_closed() {
        nt::reset();
        let buffer = load().unwrap();
        nt::with(|s| {
            assert_eq!(buffer.as_slice(), s.source);
            assert_eq!(s.closes, 1);
            assert!(!s.file_open);
            assert_eq!(s.frees, 0);
        });
        drop(buffer);
        nt::clean();
        nt::with(|s| assert_eq!((s.allocations, s.frees), (1, 1)));
        // The meaningful FILE_STANDARD_INFORMATION fields occupy 22 bytes;
        // reported tail padding is optional.
        nt::reset();
        nt::with(|s| s.config.query_bytes = 22);
        drop(load().unwrap());
        nt::clean();
    }
    #[test]
    fn open_query_and_allocation_failures_close_only_acquired_resources() {
        for stage in 0..6 {
            nt::reset();
            nt::with(|s| match stage {
                0 => s.config.open_status = NtStatus::NO_SUCH_DEVICE.raw(),
                1 => s.config.open_io_status = NtStatus::NO_SUCH_DEVICE.raw(),
                2 => s.config.null_file = true,
                3 => s.config.query_status = NtStatus::NO_SUCH_DEVICE.raw(),
                4 => s.config.query_io_status = NtStatus::NO_SUCH_DEVICE.raw(),
                _ => s.config.allocation_fail = true,
            });
            let expected = match stage {
                2 => NtStatus::UNSUCCESSFUL,
                5 => NtStatus::INSUFFICIENT_RESOURCES,
                _ => NtStatus::NO_SUCH_DEVICE,
            };
            assert_eq!(load().err(), Some(expected));
            nt::clean();
            nt::with(|s| {
                assert_eq!(s.closes, usize::from(stage != 0 && stage != 2));
                assert_eq!(s.frees, 0);
            });
        }
    }
    #[test]
    fn invalid_file_sizes_and_incomplete_metadata_fail_before_allocation() {
        for eof in [-1, 0, 128 * 1024 * 1024 + 1, i64::MAX] {
            nt::reset();
            nt::with(|s| s.config.eof = eof);
            assert_eq!(load().err(), Some(NtStatus::INVALID_PARAMETER));
            nt::clean();
            nt::with(|s| assert_eq!((s.closes, s.allocations), (1, 0)));
        }
        for bytes in [0, 16, 21, 25] {
            nt::reset();
            nt::with(|s| s.config.query_bytes = bytes);
            assert_eq!(load().err(), Some(NtStatus::UNSUCCESSFUL));
            nt::clean();
            nt::with(|s| assert_eq!((s.closes, s.allocations), (1, 0)));
        }
        nt::reset();
        nt::with(|s| s.config.is_directory = 1);
        assert_eq!(load().err(), Some(NtStatus::INVALID_PARAMETER));
        nt::clean();
    }
    #[test]
    fn short_or_inconsistent_reads_are_rejected() {
        for count in [0, 256, 258] {
            nt::reset();
            nt::with(|s| {
                s.config.read_information = count;
                s.config.read_bytes = count.min(257);
            });
            assert_eq!(load().err(), Some(NtStatus::UNSUCCESSFUL));
            nt::clean();
            nt::with(|s| assert_eq!((s.closes, s.allocations, s.frees), (1, 1, 1)));
        }
        for completion in [false, true] {
            nt::reset();
            nt::with(|s| {
                if completion {
                    s.config.read_io_status = NtStatus::NO_SUCH_DEVICE.raw()
                } else {
                    s.config.read_status = NtStatus::NO_SUCH_DEVICE.raw()
                }
            });
            assert_eq!(load().err(), Some(NtStatus::NO_SUCH_DEVICE));
            nt::clean();
            nt::with(|s| assert_eq!((s.closes, s.frees), (1, 1)));
        }
    }
    #[test]
    fn image_directory_lookup_uses_relative_names_and_preserves_buffer_ownership() {
        nt::reset();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        let buffer = unsafe { firmware::load_driver_store_gsp(ArchFamily::Ada) }.unwrap();
        nt::with(|s| assert_eq!(s.names.last().unwrap(), &(0xd1, "gsp_ga10x.bin".into())));
        drop(buffer);
        let buffer = unsafe { firmware::load_driver_store_gsp(ArchFamily::Turing) }.unwrap();
        nt::with(|s| {
            assert_eq!(s.names.last().unwrap(), &(0xd1, "gsp_tu10x.bin".into()));
            assert_eq!((s.directory_calls, s.closes), (1, 2));
        });
        unsafe { firmware::release_driver_directory() };
        nt::with(|s| assert_eq!(buffer.as_slice(), s.source));
        drop(buffer);
        unsafe { firmware::release_driver_directory() };
        nt::clean();
        nt::with(|s| assert_eq!(s.directory_closes, 1));
    }
    #[test]
    fn unsupported_uninitialized_and_directory_error_cases_do_not_open_firmware() {
        nt::reset();
        assert_eq!(
            unsafe { firmware::load_driver_store_gsp(ArchFamily::Volta) }.err(),
            Some(NtStatus::NOT_SUPPORTED)
        );
        assert_eq!(
            unsafe { firmware::load_driver_store_gsp(ArchFamily::Ada) }.err(),
            Some(NtStatus::NO_SUCH_DEVICE)
        );
        nt::with(|s| assert_eq!((s.directory_calls, s.opens), (0, 0)));
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(core::ptr::null_mut()) },
            NtStatus::INVALID_PARAMETER
        );
        nt::with(|s| s.config.directory_status = NtStatus::NO_SUCH_DEVICE.raw());
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::NO_SUCH_DEVICE
        );
        nt::reset();
        nt::with(|s| s.config.null_directory = true);
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::UNSUCCESSFUL
        );
        nt::clean();
    }
    #[test]
    fn a_failed_open_keeps_the_directory_for_retry_and_duplicate_init_is_rejected() {
        nt::reset();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::INVALID_PARAMETER
        );
        nt::with(|s| s.config.open_status = NtStatus::NO_SUCH_DEVICE.raw());
        assert_eq!(
            unsafe { firmware::load_driver_store_gsp(ArchFamily::Ada) }.err(),
            Some(NtStatus::NO_SUCH_DEVICE)
        );
        nt::with(|s| {
            assert!(s.directory_open);
            assert_eq!(s.directory_calls, 1);
            s.config.open_status = 0;
        });
        drop(unsafe { firmware::load_driver_store_gsp(ArchFamily::Ada) }.unwrap());
        unsafe { firmware::release_driver_directory() };
        nt::clean();
    }
    #[test]
    fn entry_and_unload_bodies_retire_directory_handles_on_the_correct_paths() {
        let path = nt::UnicodeString::empty();
        nt::reset();
        nt::with(|s| s.config.directory_status = NtStatus::NO_SUCH_DEVICE.raw());
        assert_eq!(DriverEntry(object(), &path), NtStatus::NO_SUCH_DEVICE.raw());
        nt::with(|s| assert_eq!(s.mini_calls, 0));
        nt::reset();
        nt::with(|s| s.mini_status = NtStatus::NOT_SUPPORTED.raw());
        assert_eq!(DriverEntry(object(), &path), NtStatus::NOT_SUPPORTED.raw());
        nt::with(|s| assert_eq!((s.mini_calls, s.directory_closes), (1, 1)));
        nt::clean();
        nt::reset();
        assert_eq!(DriverEntry(object(), &path), NtStatus::SUCCESS.raw());
        nt::with(|s| assert!(s.directory_open));
        unsafe { dxgk_ddi_unload() };
        nt::with(|s| {
            assert!(!s.directory_open);
            assert_eq!((s.directory_closes, s.admin_destroy), (1, 1));
        });
        nt::clean();
    }
    #[test]
    fn leaf_names_and_case_insensitive_role_aliases_fail_before_file_io() {
        nt::reset();
        for name in [
            "",
            ".",
            "..",
            "a/b.bin",
            "a\\b.bin",
            "C:file.bin",
            "a.bin:stream",
            "a.bin.",
            "a.bin ",
            "a\0.bin",
            "é.bin",
        ] {
            assert_eq!(
                firmware::FirmwareName::new(&name.encode_utf16().collect::<Vec<_>>()).err(),
                Some(NtStatus::INVALID_PARAMETER)
            );
        }
        assert!(firmware::FirmwareName::new(&vec![b'a' as u16; 129]).is_err());
        let mut names = leaf_units();
        assert_eq!(
            unsafe { firmware::load_ada_firmware(bundle_names(&names)) }
                .err()
                .unwrap()
                .status,
            NtStatus::NO_SUCH_DEVICE
        );
        names[1] = "ADA-GSP.BIN".encode_utf16().collect();
        assert_eq!(
            unsafe { firmware::load_ada_firmware(bundle_names(&names)) }
                .err()
                .unwrap(),
            firmware::ArtifactLoadFailure {
                role: ArtifactRole::BooterLoad,
                status: NtStatus::INVALID_PARAMETER
            }
        );
        nt::with(|s| assert_eq!((s.opens, s.allocations), (0, 0)));
        nt::clean();
    }
    #[test]
    fn loaded_bundle_owns_five_artifacts_after_files_and_directory_close() {
        nt::reset();
        bundle_sources();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        let names = leaf_units();
        let owner = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }.unwrap();
        assert_eq!(
            pinned(&owner).signature_registers().unwrap().booter_load,
            0x824148
        );
        nt::with(|s| assert_eq!((s.opens, s.closes, s.allocations, s.frees), (5, 5, 5, 0)));
        unsafe { firmware::release_driver_directory() };
        let plan = pinned(&owner).plan(bundle_fixture::fuses(), false).unwrap();
        assert_eq!(plan.payload().sizes().firmware_bytes, 4097);
        assert_eq!(plan.booter_load().signature_index(), 1);
        assert_eq!(plan.booter_unload().signature_index(), 0);
        assert_eq!(plan.scrubber().signature_index(), 1);
        assert_eq!(plan.bootloader().image(), [0x73; 1103]);
        drop(owner);
        nt::clean();
        nt::with(|s| assert_eq!(s.frees, 5));
    }
    #[test]
    fn every_bundle_open_allocation_and_read_failure_unwinds_prefix_and_retries() {
        let roles = [
            ArtifactRole::Gsp,
            ArtifactRole::BooterLoad,
            ArtifactRole::BooterUnload,
            ArtifactRole::RiscvBootloader,
            ArtifactRole::Scrubber,
        ];
        for (index, role) in roles.into_iter().enumerate() {
            for stage in 0..3 {
                nt::reset();
                bundle_sources();
                assert_eq!(
                    unsafe { firmware::initialize_driver_directory(object()) },
                    NtStatus::SUCCESS
                );
                nt::with(|s| match stage {
                    0 => s.config.open_fail_at = Some(index + 1),
                    1 => s.config.allocation_fail_at = Some(index + 1),
                    _ => s.config.read_fail_at = Some(index + 1),
                });
                let names = leaf_units();
                let failure = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }
                    .err()
                    .unwrap();
                assert_eq!(
                    failure,
                    firmware::ArtifactLoadFailure {
                        role,
                        status: if stage == 1 {
                            NtStatus::INSUFFICIENT_RESOURCES
                        } else {
                            NtStatus::NO_SUCH_DEVICE
                        }
                    }
                );
                nt::clean();
                nt::with(|s| {
                    assert_eq!(s.allocations, index + usize::from(stage != 0));
                    assert_eq!(s.frees, index + usize::from(stage == 2));
                    assert_eq!(s.closes, index + usize::from(stage != 0));
                    s.config.open_fail_at = None;
                    s.config.allocation_fail_at = None;
                    s.config.read_fail_at = None;
                });
                let owner = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }.unwrap();
                assert!(pinned(&owner).plan(bundle_fixture::fuses(), false).is_ok());
                drop(owner);
                unsafe { firmware::release_driver_directory() };
                nt::clean();
            }
        }
    }
    #[test]
    fn aggregate_bundle_budget_is_checked_before_the_next_allocation() {
        nt::reset();
        bundle_sources();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        nt::with(|s| s.config.eof_override_at = Some((2, 128 * 1024 * 1024)));
        let names = leaf_units();
        let failure = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }
            .err()
            .unwrap();
        assert_eq!(
            failure,
            firmware::ArtifactLoadFailure {
                role: ArtifactRole::BooterLoad,
                status: NtStatus::INVALID_PARAMETER
            }
        );
        nt::with(|s| {
            assert_eq!(
                (s.opens, s.closes, s.allocations, s.frees, s.reads),
                (2, 2, 1, 1, 1)
            )
        });
        unsafe { firmware::release_driver_directory() };
        nt::clean();
    }
    #[test]
    fn release_policy_prevents_mixing_and_preserves_owner_for_retry() {
        nt::reset();
        bundle_sources();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        let names = leaf_units();
        let owner = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }.unwrap();
        assert_eq!(
            unsafe {
                owner.match_release(&firmware::AdaReleasePins {
                    release: "620.85.01",
                    ..pins()
                })
            }
            .unwrap()
            .plan(bundle_fixture::fuses(), false)
            .unwrap_err()
            .role,
            ArtifactRole::Gsp
        );
        nt::with(|s| assert_eq!((s.allocations, s.frees), (5, 0)));
        assert!(pinned(&owner).plan(bundle_fixture::fuses(), false).is_ok());
        drop(owner);
        unsafe { firmware::release_driver_directory() };
        nt::clean();
        nt::with(|s| assert_eq!(s.frees, 5));
    }

    #[test]
    fn parser_failures_retain_cpu_ownership_and_allow_revalidation() {
        nt::reset();
        bundle_sources();
        assert_eq!(
            unsafe { firmware::initialize_driver_directory(object()) },
            NtStatus::SUCCESS
        );
        nt::with(|s| s.sources.get_mut("ada-scrub.bin").unwrap()[0] = 0);
        let names = leaf_units();
        let owner = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }.unwrap();
        let mut malformed = bundle_fixture::Bundle::new().scrubber;
        malformed[0] = 0;
        let policy = firmware::AdaReleasePins {
            scrubber: digest(&malformed),
            ..pins()
        };
        assert_eq!(
            unsafe { owner.match_release(&policy) }
                .unwrap()
                .plan(bundle_fixture::fuses(), false)
                .unwrap_err()
                .role,
            ArtifactRole::Scrubber
        );
        nt::with(|s| assert_eq!(s.frees, 0));
        drop(owner);
        nt::with(|s| assert_eq!(s.frees, 5));
        bundle_sources();
        let owner = unsafe { firmware::load_ada_firmware(bundle_names(&names)) }.unwrap();
        let mut fuses = bundle_fixture::fuses();
        fuses.booter_load = u32::MAX;
        assert_eq!(
            pinned(&owner).plan(fuses, false).unwrap_err().role,
            ArtifactRole::BooterLoad
        );
        assert!(pinned(&owner).plan(bundle_fixture::fuses(), false).is_ok());
        drop(owner);
        unsafe { firmware::release_driver_directory() };
        nt::clean();
        nt::with(|s| assert_eq!((s.allocations, s.frees), (10, 10)));
    }
}
