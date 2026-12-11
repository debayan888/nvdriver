// Actual wddm_memory.rs with host-only Dxgkrnl callback replacements.
mod nt {
    include!("nt_aliases.rs");
}
use interface::{BoundMemoryCallbacks, MemoryInterfacePrefix, NativeInterfaceHeader};
use memory::*;
use nv_win_abi::NtStatus;
use nv_win_core::gpu::gsp_boot::PageRun;
use std::alloc::{alloc, dealloc, Layout};
use std::sync::Mutex;

#[derive(Default)]
struct State {
    events: Vec<&'static str>,
    fail: u8,
    bad: u8,
    cache: u32,
    object: bool,
    adapter_object: bool,
    mapped: bool,
    base: usize,
    capacity: usize,
    mapping_size: usize,
    adl: usize,
    adl_token: usize,
    pages: Vec<usize>,
    scattered: bool,
}
static STATE: Mutex<Option<State>> = Mutex::new(None);
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(STATE.lock().unwrap().as_mut().unwrap())
}
fn reset() {
    let mut state = STATE.lock().unwrap();
    if let Some(s) = state.as_ref() {
        assert!(!s.object && !s.mapped && s.base == 0 && s.adl == 0);
    }
    *state = Some(State::default());
}
const ADAPTER: usize = 0xd1;
const PHYSICAL_OBJECT: usize = 0x110;
const ADAPTER_OBJECT: usize = 0x220;
const LOGICAL: u64 = 0x2_0000_0000;
const PHYSICAL: u64 = 0x1000_0000;
const HIGH_PHYSICAL: u64 = 0x00ff_ffff_ffff;
const HIGH_DEVICE: u64 = 0x0000_7fff_ffff_ffff;

unsafe extern "system" fn create(args: *mut CreateMemoryArgs) -> i32 {
    let a = unsafe { &mut *args };
    with(|s| {
        s.events.push("create");
        assert!(!s.object);
        assert_eq!(a.adapter as usize, ADAPTER);
        assert_eq!(a.context, 0);
        assert_eq!(a.cache_type, s.cache);
        assert_eq!(a.properties[..3], [0, HIGH_PHYSICAL, 0]);
        assert_eq!(
            a.properties[3],
            if a.memory_type == PHYSICAL_MEMORY_MDL {
                4
            } else {
                0
            }
        );
        assert!(
            a.memory_type == PHYSICAL_MEMORY_MDL || a.memory_type == PHYSICAL_MEMORY_CONTIGUOUS
        );
        assert_eq!(a.size % 4096, 0);
        assert!(a.size <= 0x10000);
        if s.fail == 1 {
            return NtStatus::NO_SUCH_DEVICE.raw();
        }
        if s.bad == 1 {
            return 0;
        }
        if s.bad == 12 {
            s.adapter_object = true;
            a.adapter_object = ADAPTER_OBJECT as nt::Handle;
            return 0;
        }
        s.capacity = a.size;
        s.mapping_size = a.size + 32;
        let layout = Layout::from_size_align(a.size + 48, 4096).unwrap();
        s.base = unsafe { alloc(layout) } as usize;
        assert_ne!(s.base, 0);
        unsafe { core::ptr::write_bytes(s.base as *mut u8, 0xa5, a.size + 48) };
        s.object = true;
        s.adapter_object = s.bad != 2;
        a.physical_object = PHYSICAL_OBJECT as nt::Handle;
        if s.adapter_object {
            a.adapter_object = ADAPTER_OBJECT as nt::Handle;
        }
        0
    })
}
unsafe extern "system" fn map(args: *mut MapMemoryArgs) -> i32 {
    let a = unsafe { &mut *args };
    with(|s| {
        s.events.push("map");
        assert!(s.object && !s.mapped);
        assert_eq!(
            (a.physical_object as usize, a.access_mode, a.offset, a.size),
            (PHYSICAL_OBJECT, 0, 0, s.capacity)
        );
        if s.fail == 2 {
            return NtStatus::NO_SUCH_DEVICE.raw();
        }
        if s.bad == 3 {
            return 0;
        }
        s.mapped = true;
        a.mapped_address = s.base as nt::Pvoid;
        a.size = s.mapping_size;
        a.offset = if s.bad == 4 { s.mapping_size + 1 } else { 16 };
        0
    })
}
unsafe extern "system" fn allocate_adl(args: *mut AllocateAdlArgs) -> i32 {
    let a = unsafe { &mut *args };
    with(|s| {
        s.events.push("adl");
        assert!(s.object && s.mapped && s.adl == 0);
        assert_eq!(
            (a.adapter_object as usize, a.offset, a.size),
            (ADAPTER_OBJECT, 0, s.capacity)
        );
        assert!(a.flags == ADL_REQUIRE_CONTIGUOUS || a.flags == ADL_PREFER_CONTIGUOUS);
        if s.fail == 3 {
            return NtStatus::NO_SUCH_DEVICE.raw();
        }
        if s.bad == 5 {
            return 0;
        }
        let scattered = s.scattered || s.bad == 8 || s.bad == 11;
        let pages = s.capacity / 4096;
        s.pages = (0..pages)
            .map(|index| {
                if index < 2 {
                    0x100000 + index
                } else {
                    0x400000 + index - 2
                }
            })
            .collect();
        let descriptor = AddressDescriptorList {
            page_count: if s.bad == 6 {
                pages as u32 + 1
            } else {
                pages as u32
            },
            flags: if s.bad == 7 {
                2
            } else if scattered {
                0
            } else {
                1
            },
            page_data: if s.bad == 9 {
                usize::MAX
            } else if s.bad == 11 {
                0
            } else if scattered {
                s.pages.as_ptr() as usize
            } else {
                LOGICAL as usize / 4096
            },
        };
        s.adl = Box::into_raw(Box::new(descriptor)) as usize;
        s.adl_token = s.adl;
        a.adl = s.adl as *mut AddressDescriptorList;
        0
    })
}
unsafe extern "system" fn free_adl(args: *const FreeAdlArgs) {
    let a = unsafe { &*args };
    with(|s| {
        s.events.push("free_adl");
        assert!(s.mapped && s.adl != 0);
        assert_eq!(
            (a.adapter_object as usize, a.adl as usize),
            (ADAPTER_OBJECT, s.adl_token)
        );
        unsafe { drop(Box::from_raw(s.adl as *mut AddressDescriptorList)) };
        s.adl = 0;
    });
}
unsafe extern "system" fn unmap(args: *const UnmapMemoryArgs) {
    let a = unsafe { &*args };
    with(|s| {
        s.events.push("unmap");
        assert!(s.mapped && s.adl == 0);
        assert_eq!(
            (a.physical_object as usize, a.base_address as usize, a.size),
            (PHYSICAL_OBJECT, s.base, s.mapping_size)
        );
        s.mapped = false;
    });
}
unsafe extern "system" fn destroy(args: *const DestroyMemoryArgs) {
    let a = unsafe { &*args };
    with(|s| {
        s.events.push("destroy");
        assert!(s.object && !s.mapped && s.adl == 0);
        assert_eq!(a.physical_object as usize, PHYSICAL_OBJECT);
        assert_eq!(
            a.adapter_object as usize,
            if s.adapter_object { ADAPTER_OBJECT } else { 0 }
        );
        for index in (0..16).chain(s.capacity + 16..s.capacity + 48) {
            assert_eq!(
                unsafe { *(s.base as *const u8).add(index) },
                0xa5,
                "CPU alignment prefix/tail guard changed"
            );
        }
        unsafe {
            dealloc(
                s.base as *mut u8,
                Layout::from_size_align(s.capacity + 48, 4096).unwrap(),
            )
        };
        s.object = false;
        s.adapter_object = false;
        s.base = 0;
    });
}
unsafe extern "system" fn close_adapter(args: *const CloseAdapterArgs) {
    let a = unsafe { &*args };
    with(|s| {
        s.events.push("close_adapter");
        assert!(!s.object && !s.mapped && s.adl == 0 && s.adapter_object);
        assert_eq!(a.adapter_object as usize, ADAPTER_OBJECT);
        s.adapter_object = false;
    });
}
fn callbacks() -> MemoryCallbacks {
    MemoryCallbacks {
        create: Some(create),
        destroy: Some(destroy),
        map: Some(map),
        unmap: Some(unmap),
        allocate_adl: Some(allocate_adl),
        free_adl: Some(free_adl),
        close_adapter: Some(close_adapter),
    }
}
unsafe fn allocate(
    api: &MemoryCallbacks,
    bytes: usize,
    kind: AllocationKind,
) -> Result<WddmMemory, NtStatus> {
    unsafe {
        WddmMemory::allocate(
            api,
            ADAPTER as nt::Handle,
            bytes,
            HIGH_PHYSICAL,
            HIGH_DEVICE,
            CachePolicy::Cached,
            kind,
        )
    }
}
fn clean() {
    with(|s| assert!(!s.object && !s.adapter_object && !s.mapped && s.base == 0 && s.adl == 0));
}
fn native_interface() -> MemoryInterfacePrefix {
    MemoryInterfacePrefix {
        header: NativeInterfaceHeader {
            size: core::mem::size_of::<MemoryInterfacePrefix>() as u32,
            version: nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM3_2,
            device_handle: ADAPTER as nt::Handle,
        },
        before_memory: [core::ptr::null_mut(); 60],
        create: create as *const () as nt::Pvoid,
        destroy: destroy as *const () as nt::Pvoid,
        map: map as *const () as nt::Pvoid,
        unmap: unmap as *const () as nt::Pvoid,
        allocate_adl: allocate_adl as *const () as nt::Pvoid,
        free_adl: free_adl as *const () as nt::Pvoid,
        open_adapter: core::ptr::null_mut(),
        close_adapter: close_adapter as *const () as nt::Pvoid,
    }
}
unsafe fn capture(
    table: &MemoryInterfacePrefix,
    available: usize,
) -> Result<BoundMemoryCallbacks, NtStatus> {
    unsafe {
        BoundMemoryCallbacks::capture((table as *const MemoryInterfacePrefix).cast(), available)
    }
}

#[test]
fn capture_copies_original_callbacks_and_handles_unaligned_native_storage() {
    reset();
    with(|s| s.cache = 1);
    let mut table = native_interface();
    let size = core::mem::size_of_val(&table);
    let binding = unsafe { capture(&table, size) }.unwrap();
    table.create = core::ptr::null_mut();
    table.header.device_handle = core::ptr::null_mut();
    with(|s| assert!(s.events.is_empty()));
    let owner = unsafe {
        WddmMemory::allocate(
            binding.callbacks(),
            binding.adapter_handle(),
            4096,
            HIGH_PHYSICAL,
            HIGH_DEVICE,
            CachePolicy::Cached,
            AllocationKind::Pages,
        )
    }
    .unwrap();
    drop(owner);
    clean();
    let table = native_interface();
    let mut bytes = vec![0xa5; size + 2];
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&table as *const MemoryInterfacePrefix).cast::<u8>(),
            bytes.as_mut_ptr().add(1),
            size,
        )
    };
    let binding = unsafe { BoundMemoryCallbacks::capture(bytes.as_ptr().add(1), size) }.unwrap();
    bytes.fill(0);
    assert_eq!(binding.adapter_handle() as usize, ADAPTER);
    drop(unsafe { allocate(binding.callbacks(), 4096, AllocationKind::Pages) }.unwrap());
    clean();
}
#[test]
fn advertised_size_does_not_override_supplied_buffer_length() {
    reset();
    let table = native_interface();
    assert_eq!(
        unsafe { capture(&table, 0xa0) }.err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    with(|s| assert!(s.events.is_empty()));
    clean();
}
#[test]
fn interface_header_and_real_truncations_fail_without_callback_calls() {
    reset();
    let mut table = native_interface();
    let size = core::mem::size_of_val(&table);
    assert_eq!(
        unsafe { BoundMemoryCallbacks::capture(core::ptr::null(), size) }.err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    for available in 0..core::mem::size_of::<NativeInterfaceHeader>() {
        assert_eq!(
            unsafe { capture(&table, available) }.err(),
            Some(NtStatus::INVALID_PARAMETER)
        );
    }
    table.header.size = 15;
    assert_eq!(
        unsafe { capture(&table, size) }.err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    table.header.size = u32::MAX;
    assert_eq!(
        unsafe { capture(&table, size) }.err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    // A genuinely short allocation that advertises only its own 0xa0-byte extent.
    let header = NativeInterfaceHeader {
        size: 0xa0,
        version: nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM3_2,
        device_handle: ADAPTER as nt::Handle,
    };
    let mut bytes = vec![0xa5; 0xa0];
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&header as *const NativeInterfaceHeader).cast::<u8>(),
            bytes.as_mut_ptr(),
            core::mem::size_of_val(&header),
        )
    };
    assert_eq!(
        unsafe { BoundMemoryCallbacks::capture(bytes.as_ptr(), bytes.len()) }.err(),
        Some(NtStatus::NOT_SUPPORTED)
    );
    with(|s| assert!(s.events.is_empty()));
    clean();
}
#[test]
fn capture_requires_a_known_version_adapter_and_every_used_callback() {
    reset();
    let size = core::mem::size_of::<MemoryInterfacePrefix>();
    for version in [
        nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM3_0,
        nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM3_1,
        nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM3_2,
    ] {
        let mut table = native_interface();
        table.header.version = version;
        assert!(unsafe { capture(&table, size) }.is_ok());
    }
    for version in [
        0,
        nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM2_7,
        u32::MAX,
    ] {
        let mut table = native_interface();
        table.header.version = version;
        assert_eq!(
            unsafe { capture(&table, size) }.err(),
            Some(NtStatus::NOT_SUPPORTED)
        );
    }
    for field in 0..8 {
        let mut table = native_interface();
        match field {
            0 => table.create = core::ptr::null_mut(),
            1 => table.destroy = core::ptr::null_mut(),
            2 => table.map = core::ptr::null_mut(),
            3 => table.unmap = core::ptr::null_mut(),
            4 => table.allocate_adl = core::ptr::null_mut(),
            5 => table.free_adl = core::ptr::null_mut(),
            6 => table.close_adapter = core::ptr::null_mut(),
            _ => table.header.device_handle = core::ptr::null_mut(),
        }
        assert_eq!(
            unsafe { capture(&table, size) }.err(),
            Some(if field == 7 {
                NtStatus::INVALID_PARAMETER
            } else {
                NtStatus::NOT_SUPPORTED
            })
        );
    }
    with(|s| assert!(s.events.is_empty()));
    clean();
}

#[test]
fn logical_adl_addresses_are_used_instead_of_cpu_physical_addresses() {
    reset();
    with(|s| s.cache = 1);
    let api = callbacks();
    let owner = unsafe { allocate(&api, 4097, AllocationKind::Contiguous) }.unwrap();
    assert_eq!((owner.len(), owner.capacity()), (4097, 8192));
    assert!(!owner.is_empty());
    assert!(unsafe { owner.storage() }.iter().all(|b| *b == 0));
    let sentinel = PageRun::new(0xa5, 0xa5);
    let mut runs = [sentinel; 2];
    assert_eq!(owner.page_runs(&mut runs).unwrap(), 1);
    assert_eq!((runs[0].dma, runs[0].bytes), (LOGICAL, 8192));
    assert_ne!(runs[0].dma, PHYSICAL);
    assert_eq!((runs[1].dma, runs[1].bytes), (sentinel.dma, sentinel.bytes));
    drop(owner);
    clean();
    with(|s| {
        assert_eq!(
            s.events,
            ["create", "map", "adl", "free_adl", "unmap", "destroy"]
        )
    });
}
#[test]
fn scattered_logical_pages_coalesce_and_short_output_is_unchanged() {
    reset();
    with(|s| {
        s.cache = 1;
        s.scattered = true;
    });
    let api = callbacks();
    let owner = unsafe { allocate(&api, 5 * 4096, AllocationKind::Pages) }.unwrap();
    let mut short = [PageRun::new(0xa5, 0xa5)];
    assert_eq!(
        owner.page_runs(&mut short),
        Err(NtStatus::INVALID_PARAMETER)
    );
    assert_eq!((short[0].dma, short[0].bytes), (0xa5, 0xa5));
    let mut runs = [PageRun::new(0xa5, 0xa5); 3];
    assert_eq!(owner.page_runs(&mut runs).unwrap(), 2);
    assert_eq!((runs[0].dma, runs[0].bytes), (0x1_0000_0000, 8192));
    assert_eq!((runs[1].dma, runs[1].bytes), (0x4_0000_0000, 12288));
    assert_eq!(runs[2].dma, 0xa5);
    drop(owner);
    clean();
}
#[test]
fn allocation_failures_unwind_dependencies_and_allow_retry() {
    for stage in 1..=3 {
        reset();
        with(|s| {
            s.cache = 1;
            s.fail = stage;
        });
        let api = callbacks();
        assert_eq!(
            unsafe { allocate(&api, 4096, AllocationKind::Pages) }.err(),
            Some(NtStatus::NO_SUCH_DEVICE)
        );
        clean();
        with(|s| {
            let expected = match stage {
                1 => vec!["create"],
                2 => vec!["create", "map", "destroy"],
                _ => vec!["create", "map", "adl", "unmap", "destroy"],
            };
            assert_eq!(s.events, expected);
            s.fail = 0;
        });
        drop(unsafe { allocate(&api, 4096, AllocationKind::Pages) }.unwrap());
        clean();
    }
}
#[test]
fn malformed_outputs_and_device_address_overflow_fail_before_publication() {
    for bad in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12] {
        reset();
        with(|s| {
            s.cache = 1;
            s.bad = bad;
        });
        let api = callbacks();
        let highest = if bad == 10 { 4095 } else { HIGH_DEVICE };
        let kind = if bad == 11 {
            AllocationKind::Pages
        } else {
            AllocationKind::Contiguous
        };
        assert_eq!(
            unsafe {
                WddmMemory::allocate(
                    &api,
                    ADAPTER as nt::Handle,
                    4096,
                    HIGH_PHYSICAL,
                    highest,
                    CachePolicy::Cached,
                    kind,
                )
            }
            .err(),
            Some(NtStatus::UNSUCCESSFUL)
        );
        clean();
    }
}
#[test]
fn invalid_inputs_and_missing_callbacks_do_not_allocate() {
    reset();
    let api = callbacks();
    for bytes in [
        0,
        usize::MAX,
        isize::MAX as usize,
        ((u32::MAX as usize) + 1) * 4096,
    ] {
        assert_eq!(
            unsafe { allocate(&api, bytes, AllocationKind::Pages) }.err(),
            Some(NtStatus::INVALID_PARAMETER)
        );
    }
    for missing in 0..7 {
        let mut api = callbacks();
        match missing {
            0 => api.create = None,
            1 => api.destroy = None,
            2 => api.map = None,
            3 => api.unmap = None,
            4 => api.allocate_adl = None,
            5 => api.free_adl = None,
            _ => api.close_adapter = None,
        }
        assert_eq!(
            unsafe { allocate(&api, 4096, AllocationKind::Pages) }.err(),
            Some(NtStatus::INVALID_PARAMETER)
        );
    }
    assert_eq!(
        unsafe {
            WddmMemory::allocate(
                &api,
                core::ptr::null_mut(),
                4096,
                HIGH_PHYSICAL,
                HIGH_DEVICE,
                CachePolicy::Cached,
                AllocationKind::Pages,
            )
        }
        .err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    assert_eq!(
        unsafe {
            WddmMemory::allocate(
                &api,
                ADAPTER as nt::Handle,
                4096,
                u64::MAX,
                HIGH_DEVICE,
                CachePolicy::Cached,
                AllocationKind::Pages,
            )
        }
        .err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    with(|s| assert!(s.events.is_empty()));
    clean();
}
#[test]
fn cache_policies_adjusted_cpu_views_and_idempotent_close_preserve_guards() {
    for kind in [AllocationKind::Pages, AllocationKind::Contiguous] {
        for (cache, expected) in [
            (CachePolicy::NonCached, 0),
            (CachePolicy::Cached, 1),
            (CachePolicy::WriteCombined, 2),
        ] {
            reset();
            with(|s| s.cache = expected);
            let api = callbacks();
            let mut owner = unsafe {
                WddmMemory::allocate(
                    &api,
                    ADAPTER as nt::Handle,
                    33,
                    HIGH_PHYSICAL,
                    HIGH_DEVICE,
                    cache,
                    kind,
                )
            }
            .unwrap();
            unsafe { owner.storage_mut()[4095] = 0x71 };
            assert_eq!(unsafe { owner.storage() }[4095], 0x71);
            unsafe {
                owner.close();
                owner.close();
            }
            assert!(owner.is_empty());
            assert_eq!(owner.capacity(), 0);
            assert!(unsafe { owner.storage() }.is_empty());
            assert!(unsafe { owner.storage_mut() }.is_empty());
            assert_eq!(owner.page_runs(&mut []).unwrap(), 0);
            drop(owner);
            clean();
            with(|s| {
                assert_eq!(
                    s.events,
                    ["create", "map", "adl", "free_adl", "unmap", "destroy"]
                )
            });
        }
    }
}
