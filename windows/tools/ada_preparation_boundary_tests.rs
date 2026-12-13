// Multi-object Dxgkrnl and private NonPagedPool mocks. No device/driver is opened.
mod nt {
    include!("nt_aliases.rs");
    pub unsafe extern "system" fn ExAllocatePool2(flags: u64, bytes: usize, tag: u32) -> Pvoid {
        #[cfg(test)]
        super::device_lifetime::unlocked();
        assert_eq!((flags, tag), (POOL_FLAG_NON_PAGED, NVWIN_POOL_TAG));
        super::with(|s| {
            s.pool_calls += 1;
            if s.pool_failure == Some(s.pool_calls) {
                return core::ptr::null_mut();
            }
            assert!(bytes > 0 && bytes < 0x10000);
            let layout = std::alloc::Layout::from_size_align(bytes + 16, 16).unwrap();
            let p = unsafe { std::alloc::alloc(layout) };
            assert!(!p.is_null());
            unsafe { core::ptr::write_bytes(p, 0xa5, bytes + 16) };
            s.pool.insert(p as usize, (layout, bytes));
            p.cast()
        })
    }
    pub unsafe extern "system" fn ExFreePoolWithTag(p: Pvoid, tag: u32) {
        #[cfg(test)]
        super::device_lifetime::unlocked();
        assert_eq!(tag, NVWIN_POOL_TAG);
        super::with(|s| {
            let (layout, bytes) = s
                .pool
                .remove(&(p as usize))
                .expect("unknown private pool free");
            for i in bytes..bytes + 16 {
                assert_eq!(unsafe { *p.cast::<u8>().add(i) }, 0xa5);
            }
            unsafe { std::alloc::dealloc(p.cast(), layout) };
            s.pool_frees += 1;
        });
    }
}
use nv_win_abi::NtStatus;
use nv_win_core::gpu::ada_artifacts::AdaArtifactPlan;
use nv_win_core::gpu::ada_wpr::FramebufferInputs;
use preparation::{AdaPreparedMemory, PreparedBuffer, PreparedHs};
use std::alloc::{alloc, dealloc, Layout};
use std::collections::BTreeMap;
use std::sync::Mutex;
use wddm_interface::{BoundMemoryCallbacks, MemoryInterfacePrefix, NativeInterfaceHeader};
use wddm_memory::*;
#[path = "support/ada_artifacts.rs"]
mod fixture;

struct Object {
    id: usize,
    role: usize,
    base: usize,
    bytes: usize,
    mapped: bool,
    adl: usize,
    pages: Vec<usize>,
}
#[derive(Default)]
struct State {
    pool: BTreeMap<usize, (Layout, usize)>,
    pool_calls: usize,
    pool_frees: usize,
    pool_failure: Option<usize>,
    objects: BTreeMap<usize, Object>,
    creates: usize,
    destroys: usize,
    fail_object: Option<usize>,
    fail_stage: u8,
    alias: bool,
    alias_fwsec: bool,
    queue_alias: Option<u64>,
    overflow: bool,
}
static STATE: Mutex<Option<State>> = Mutex::new(None);
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(STATE.lock().unwrap().as_mut().unwrap())
}
fn reset() {
    let mut s = STATE.lock().unwrap();
    if let Some(old) = s.as_ref() {
        assert!(old.pool.is_empty() && old.objects.is_empty());
    }
    *s = Some(State::default());
}
fn clean() {
    with(|s| assert!(s.pool.is_empty() && s.objects.is_empty()));
}
const ADAPTER: usize = 0xd1;
const HIGH_PHYSICAL: u64 = 0xff_ffff_ffff;
const HIGH_DEVICE: u64 = 0x7fff_ffff_ffff;
fn physical(id: usize) -> usize {
    0x1000 + id * 16
}
fn adapter(id: usize) -> usize {
    0x2000 + id * 16
}
fn logical(id: usize) -> u64 {
    (id as u64) << 32
}

unsafe extern "system" fn create(a: *mut CreateMemoryArgs) -> i32 {
    let a = unsafe { &mut *a };
    with(|s| {
        s.creates += 1;
        let id = s.creates;
        let role = s.objects.len() + 1;
        assert_eq!(
            (a.adapter as usize, a.cache_type, a.context),
            (ADAPTER, 1, 0)
        );
        assert_eq!(a.properties[..3], [0, HIGH_PHYSICAL, 0]);
        assert_eq!(
            a.memory_type,
            if matches!(role, 3 | 21) {
                PHYSICAL_MEMORY_MDL
            } else {
                PHYSICAL_MEMORY_CONTIGUOUS
            }
        );
        assert_eq!(a.properties[3], if matches!(role, 3 | 21) { 4 } else { 0 });
        if s.fail_object == Some(id) && s.fail_stage == 1 {
            return NtStatus::NO_SUCH_DEVICE.raw();
        }
        assert!(a.size > 0 && a.size <= 0xc1000);
        let base = unsafe { alloc(Layout::from_size_align(a.size + 48, 4096).unwrap()) };
        assert!(!base.is_null());
        unsafe { core::ptr::write_bytes(base, 0xa5, a.size + 48) };
        s.objects.insert(
            physical(id),
            Object {
                id,
                role,
                base: base as usize,
                bytes: a.size,
                mapped: false,
                adl: 0,
                pages: Vec::new(),
            },
        );
        a.physical_object = physical(id) as nt::Handle;
        a.adapter_object = adapter(id) as nt::Handle;
        0
    })
}
unsafe extern "system" fn map(a: *mut MapMemoryArgs) -> i32 {
    let a = unsafe { &mut *a };
    with(|s| {
        let o = s.objects.get_mut(&(a.physical_object as usize)).unwrap();
        assert_eq!(
            (a.offset, a.size, a.access_mode),
            (0, o.bytes, ACCESS_KERNEL_MODE)
        );
        if s.fail_object == Some(o.id) && s.fail_stage == 2 {
            return NtStatus::NO_SUCH_DEVICE.raw();
        }
        o.mapped = true;
        a.offset = 16;
        a.size = o.bytes + 32;
        a.mapped_address = o.base as nt::Pvoid;
        0
    })
}
unsafe extern "system" fn adl(a: *mut AllocateAdlArgs) -> i32 {
    let a = unsafe { &mut *a };
    with(|s| {
        let id = (a.adapter_object as usize - 0x2000) / 16;
        let o = s.objects.get_mut(&physical(id)).unwrap();
        assert!(o.mapped);
        let role = o.role;
        assert_eq!((a.offset, a.size), (0, o.bytes));
        assert_eq!(
            a.flags,
            if matches!(role, 3 | 21) {
                ADL_PREFER_CONTIGUOUS
            } else {
                ADL_REQUIRE_CONTIGUOUS
            }
        );
        if s.fail_object == Some(id) && s.fail_stage == 3 {
            return NtStatus::NO_SUCH_DEVICE.raw();
        }
        let base = if s.alias_fwsec && role == 10 {
            logical(3)
        } else if s.alias && role == 2 {
            logical(id - 1)
        } else {
            logical(id)
        };
        o.pages = (0..o.bytes / 4096)
            .map(|page| ((base + page as u64 * 0x20_0000) / 4096) as usize)
            .collect();
        if role == 21 {
            if let Some(alias) = s.queue_alias {
                o.pages[192] = (alias / 4096) as usize;
            }
        }
        let data = if s.overflow && role == 1 {
            usize::MAX / 4096
        } else if matches!(role, 3 | 21) {
            o.pages.as_ptr() as usize
        } else {
            base as usize / 4096
        };
        let value = AddressDescriptorList {
            page_count: (o.bytes / 4096) as u32,
            flags: if matches!(role, 3 | 21) {
                0
            } else {
                ADL_CONTIGUOUS
            },
            page_data: data,
        };
        o.adl = Box::into_raw(Box::new(value)) as usize;
        a.adl = o.adl as *mut AddressDescriptorList;
        0
    })
}
unsafe extern "system" fn free_adl(a: *const FreeAdlArgs) {
    let a = unsafe { &*a };
    with(|s| {
        let id = (a.adapter_object as usize - 0x2000) / 16;
        let o = s.objects.get_mut(&physical(id)).unwrap();
        assert!(o.mapped);
        assert_eq!(a.adl as usize, o.adl);
        unsafe { drop(Box::from_raw(o.adl as *mut AddressDescriptorList)) };
        o.adl = 0;
    });
}
unsafe extern "system" fn unmap(a: *const UnmapMemoryArgs) {
    let a = unsafe { &*a };
    with(|s| {
        let o = s.objects.get_mut(&(a.physical_object as usize)).unwrap();
        assert!(o.mapped && o.adl == 0);
        assert_eq!((a.base_address as usize, a.size), (o.base, o.bytes + 32));
        o.mapped = false;
    });
}
unsafe extern "system" fn destroy(a: *const DestroyMemoryArgs) {
    let a = unsafe { &*a };
    with(|s| {
        let o = s.objects.remove(&(a.physical_object as usize)).unwrap();
        assert!(!o.mapped && o.adl == 0);
        assert_eq!(a.adapter_object as usize, adapter(o.id));
        for index in (0..16).chain(o.bytes + 16..o.bytes + 48) {
            assert_eq!(unsafe { *(o.base as *const u8).add(index) }, 0xa5);
        }
        unsafe {
            dealloc(
                o.base as *mut u8,
                Layout::from_size_align(o.bytes + 48, 4096).unwrap(),
            )
        };
        s.destroys += 1;
    });
}
unsafe extern "system" fn close_adapter(_: *const CloseAdapterArgs) {
    panic!("normal valid creation must destroy paired handles once");
}
fn binding() -> BoundMemoryCallbacks {
    let native = MemoryInterfacePrefix {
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
        allocate_adl: adl as *const () as nt::Pvoid,
        free_adl: free_adl as *const () as nt::Pvoid,
        open_adapter: core::ptr::null_mut(),
        close_adapter: close_adapter as *const () as nt::Pvoid,
    };
    unsafe {
        BoundMemoryCallbacks::capture(
            (&native as *const MemoryInterfacePrefix).cast(),
            core::mem::size_of_val(&native),
        )
    }
    .unwrap()
}
fn inputs(platform: FramebufferInputs) -> preparation::BootInputs {
    use nv_win_core::gpu::ada_queue::{NormalArgs, StackPlacement};
    preparation::BootInputs {
        platform,
        logging: true,
        args: NormalArgs {
            gpu_instance: 7,
            paging_config: platform.paging_config.into(),
            stack: StackPlacement::Default,
            confidential_compute: false,
            secure_ai: false,
        },
    }
}
fn platform() -> FramebufferInputs {
    FramebufferInputs {
        fb_size: 6 << 30,
        vga_workspace_offset: None,
        mmu_lock_start: None,
        top_reserved_size: 0,
        frts_size: 1 << 20,
        non_wpr_heap_size: 1 << 20,
        wpr_heap_size: 88 << 20,
        vf_partition_count: 0,
        boost_clocks: false,
        paging_config: 0,
    }
}
fn boot<'a>(
    sources: &'a fixture::Bundle,
    rom: &'a [u8],
    adapter: usize,
    fuse: u32,
) -> Result<laptop_boot::LaptopBootPlan<'a>, nv_win_core::gpu::ga10x_gsp::LayoutError> {
    let files =
        AdaArtifactPlan::parse(sources.bytes(), fixture::fuses(), false, "620.85.02").unwrap();
    laptop_boot::LaptopBootPlan::new(files, adapter as nt::Handle, rom, fuse)
}
unsafe fn prepare(plan: &laptop_boot::LaptopBootPlan<'_>) -> Result<AdaPreparedMemory, NtStatus> {
    unsafe {
        AdaPreparedMemory::prepare(
            &binding(),
            plan,
            inputs(platform()),
            HIGH_PHYSICAL,
            HIGH_DEVICE,
            4 << 20,
        )
    }
}
fn r64(b: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(b[offset..offset + 8].try_into().unwrap())
}

#[test]
fn all_21_buffers_contain_exact_prepared_bytes_and_logical_addresses() {
    reset();
    let sources = fixture::Bundle::new();
    let original = sources.gsp.clone();
    let rom = executable_fixture();
    let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
    let mut owner = unsafe { prepare(&plan) }.unwrap();
    assert_eq!(owner.normal_boot_argument(), logical(1));
    let meta = unsafe { owner.bytes(PreparedBuffer::Metadata) };
    let frts = owner.frts_region().unwrap().framebuffer_offset();
    assert_eq!(frts, r64(meta, 0x98));
    assert_eq!(frts + (1 << 20), r64(meta, 0xa8));
    assert_eq!(r64(meta, 16), logical(2));
    assert_eq!(r64(meta, 32), logical(4));
    assert_eq!(r64(meta, 72), logical(5));
    assert_eq!(r64(meta, 80), 512);
    assert_eq!(r64(meta, 248), 0);
    assert!(meta[256..].iter().all(|v| *v == 0));
    let table = unsafe { owner.bytes(PreparedBuffer::PageTables) };
    assert_eq!(r64(table, 0), logical(2) + 4096);
    assert_eq!(r64(table, 4096), logical(2) + 8192);
    assert_eq!(r64(table, 8192), logical(3));
    assert_eq!(r64(table, 8200), logical(3) + 0x20_0000);
    let image = unsafe { owner.bytes(PreparedBuffer::Firmware) };
    assert_eq!(&image[..4097], &[0x51; 4097]);
    assert!(image[4097..].iter().all(|v| *v == 0));
    let signature = unsafe { owner.bytes(PreparedBuffer::Signature) };
    assert_eq!(signature.len(), 512);
    assert_eq!(&signature[..257], &[0x62; 257]);
    assert!(signature[257..].iter().all(|v| *v == 0));
    let boot = unsafe { owner.bytes(PreparedBuffer::Bootloader) };
    assert_eq!(&boot[..1103], &[0x73; 1103]);
    assert!(boot[1103..].iter().all(|v| *v == 0));
    assert!(unsafe { owner.bytes(PreparedBuffer::CrashReport) }
        .iter()
        .all(|v| *v == 0));
    for (role, value) in [
        (PreparedBuffer::BooterLoad, 0x32),
        (PreparedBuffer::BooterUnload, 0x41),
        (PreparedBuffer::Scrubber, 0x82),
    ] {
        assert_eq!(&unsafe { owner.bytes(role) }[896..1280], &[value; 384]);
    }
    for (role, id) in [
        (PreparedHs::BooterLoad, 7),
        (PreparedHs::BooterUnload, 8),
        (PreparedHs::Scrubber, 9),
    ] {
        let plan = owner.hs_dma_plan(role).unwrap();
        let lease = owner.hs_launch_lease(role).unwrap();
        assert_eq!(
            lease.plan().engine(),
            nv_win_core::gpu::falcon_reset::AdaFalcon::Sec2
        );
        assert_eq!(lease.plan().dma(), &plan);
        assert_eq!(
            plan.imem().source_base() + u64::from(plan.imem().source_offset()),
            logical(id) + 256
        );
        assert_eq!(plan.dmem().source_offset(), 0);
    }
    let lib = unsafe { owner.bytes(PreparedBuffer::LibosTable) };
    let args = unsafe { owner.bytes(PreparedBuffer::RmArgs) };
    let queues = unsafe { owner.bytes(PreparedBuffer::Queues) };
    assert_eq!(r64(lib, 264), logical(20));
    assert!(lib[288..].iter().all(|&b| b == 0));
    assert_eq!(&args[..4], b"GSP ");
    assert_eq!(r64(args, 24), logical(21));
    assert_eq!(r64(args, 40), 0x41000);
    assert_eq!(args[100], 7);
    for i in 0..193 {
        assert_eq!(r64(queues, i * 8), logical(21) + i as u64 * 0x20_0000);
    }
    for (i, value) in [2u32, 0x40000, 4096, 63, 4096].into_iter().enumerate() {
        assert_eq!(&queues[4096 + i * 4..4100 + i * 4], &value.to_le_bytes());
    }
    assert!(queues[193 * 8..4096]
        .iter()
        .chain(&queues[4096 + 20..])
        .all(|&v| v == 0));
    use PreparedBuffer::*;
    for (i, role) in [
        LogInit, LogIntr, LogRm, LogMnoc, LogDbg, LogRoot, LogRmon, LogKernel,
    ]
    .into_iter()
    .enumerate()
    {
        let log = unsafe { owner.bytes(role) };
        let base = logical(12 + i);
        assert_eq!(r64(lib, i * 32 + 8), base);
        if matches!(i, 0..=3 | 6) {
            assert_eq!(r64(log, 0), base + 4096);
            assert_eq!(r64(log, 8192), base + 12288);
            assert!(log[12288..].iter().all(|&b| b == 0));
        } else {
            assert!(log.iter().all(|&b| b == 0));
        }
    }
    assert_eq!(sources.gsp, original);
    with(|s| assert_eq!((s.creates, s.destroys, s.pool.len()), (21, 0, 2)));
    unsafe {
        owner.close();
        owner.close();
    }
    assert_eq!(owner.frts_region().err(), Some(NtStatus::INVALID_PARAMETER));
    assert!(unsafe { owner.bytes(PreparedBuffer::Metadata) }.is_empty());
    assert_eq!(
        owner.hs_launch_lease(PreparedHs::BooterLoad).err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    assert_eq!(
        owner.hs_dma_plan(PreparedHs::BooterLoad).err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    drop(owner);
    clean();
    with(|s| assert_eq!((s.destroys, s.pool_frees), (21, 2)));
}
#[test]
fn every_object_acquisition_failure_unwinds_all_prefix_owners() {
    let sources = fixture::Bundle::new();
    let rom = executable_fixture();
    let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
    for object in 1..=21 {
        for stage in 1..=3 {
            reset();
            with(|s| {
                s.fail_object = Some(object);
                s.fail_stage = stage;
            });
            assert_eq!(
                unsafe { prepare(&plan) }.err(),
                Some(NtStatus::NO_SUCH_DEVICE)
            );
            clean();
            with(|s| {
                assert_eq!(
                    (s.creates, s.destroys, s.pool_calls, s.pool_frees),
                    (object, object - usize::from(stage == 1), 2, 2)
                )
            });
            with(|s| {
                s.fail_object = None;
                s.fail_stage = 0;
            });
            drop(unsafe { prepare(&plan) }.unwrap());
            clean();
        }
    }
}
#[test]
fn private_state_run_storage_and_budget_fail_without_leaks() {
    let sources = fixture::Bundle::new();
    let rom = executable_fixture();
    let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
    for fail in 1..=2 {
        reset();
        with(|s| s.pool_failure = Some(fail));
        assert_eq!(
            unsafe { prepare(&plan) }.err(),
            Some(NtStatus::INSUFFICIENT_RESOURCES)
        );
        clean();
        with(|s| assert_eq!((s.creates, s.pool_frees), (0, fail - 1)));
    }
    reset();
    assert_eq!(
        unsafe {
            AdaPreparedMemory::prepare(
                &binding(),
                &plan,
                inputs(platform()),
                HIGH_PHYSICAL,
                HIGH_DEVICE,
                1,
            )
        }
        .err(),
        Some(NtStatus::INSUFFICIENT_RESOURCES)
    );
    with(|s| assert_eq!((s.creates, s.pool_calls), (0, 0)));
    clean();
}
#[test]
fn overlapping_logical_allocations_bad_geometry_and_end_overflow_roll_back() {
    let sources = fixture::Bundle::new();
    let rom = executable_fixture();
    let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
    for case in 0..3 {
        reset();
        with(|s| {
            s.alias = case == 0;
            s.overflow = case == 2;
        });
        let mut p = platform();
        if case == 1 {
            p.fb_size = 0;
        }
        let result = unsafe {
            AdaPreparedMemory::prepare(
                &binding(),
                &plan,
                inputs(p),
                HIGH_PHYSICAL,
                if case == 2 { u64::MAX } else { HIGH_DEVICE },
                4 << 20,
            )
        };
        assert_eq!(
            result.err(),
            Some(if case == 1 {
                NtStatus::INVALID_PARAMETER
            } else {
                NtStatus::UNSUCCESSFUL
            })
        );
        clean();
        with(|s| assert_eq!((s.creates, s.destroys), (21, 21)));
    }
}

#[test]
fn mismatched_hs_engine_and_unloaded_signature_fail_preflight_and_release_all_owners() {
    for case in 0..2 {
        reset();
        let mut sources = fixture::Bundle::new();
        let blob = &mut sources.booter_load;
        let field = if case == 0 {
            u32::from_le_bytes(blob[40..44].try_into().unwrap()) as usize + 4
        } else {
            u32::from_le_bytes(blob[52..56].try_into().unwrap()) as usize + 12
        };
        blob[field..field + 4]
            .copy_from_slice(&(if case == 0 { 0x400u32 } else { 256u32 }).to_le_bytes());
        let parsed = AdaArtifactPlan::parse(sources.bytes(), fixture::fuses(), false, "620.85.02");
        if case == 0 {
            assert_eq!(
                parsed.unwrap_err().role,
                nv_win_core::gpu::ada_artifacts::ArtifactRole::BooterLoad
            );
            assert!(sources.bytes().signature_registers().is_err());
            with(|s| assert_eq!((s.creates, s.pool_calls), (0, 0)));
            clean();
            continue;
        }
        assert_eq!(
            unsafe { prepare(&boot(&sources, &executable_fixture(), ADAPTER, 3).unwrap()) }.err(),
            Some(NtStatus::INVALID_PARAMETER)
        );
        clean();
        with(|s| assert_eq!((s.creates, s.destroys, s.pool_frees), (21, 21, 2)));
    }
}

#[test]
fn retained_backing_survives_failed_submission_until_explicit_teardown() {
    use preparation::AdaDmaBacking;
    reset();
    let sources = fixture::Bundle::new();
    let rom = executable_fixture();
    let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
    let mut backing = AdaDmaBacking::retain(unsafe { prepare(&plan) }.unwrap()).unwrap();
    assert_eq!(backing.normal_boot_argument(), logical(1));
    assert_eq!(backing.libos_address(), logical(11));
    fn submit(owner: &mut AdaDmaBacking) -> Result<(), NtStatus> {
        let lease = owner.lease(PreparedHs::BooterLoad)?;
        assert_eq!(
            lease.plan().dma().imem().source_base()
                + u64::from(lease.plan().dma().imem().source_offset()),
            logical(7) + 256
        );
        Err(NtStatus::UNSUCCESSFUL)
    }
    assert_eq!(submit(&mut backing), Err(NtStatus::UNSUCCESSFUL));
    let lease = backing.lease(PreparedHs::FwsecFrts).unwrap();
    assert_eq!(
        lease.plan().engine(),
        nv_win_core::gpu::falcon_reset::AdaFalcon::Gsp
    );
    assert_eq!(lease.plan().dma().imem().source_base(), logical(10));
    assert_eq!(
        backing.frts_region().unwrap().framebuffer_offset(),
        0x17fe00000
    );
    with(|s| assert_eq!((s.objects.len(), s.destroys, s.pool_frees), (21, 0, 0)));
    // This fixture never submits to a device. All access has stopped.
    let mut released = unsafe { backing.into_quiescent() };
    unsafe { released.close() };
    clean();
    with(|s| assert_eq!((s.destroys, s.pool_frees), (21, 2)));
    assert!(matches!(
        AdaDmaBacking::retain(released),
        Err(NtStatus::INVALID_PARAMETER)
    ));
}

#[cfg(test)]
include!("rom_fixture.rs");

#[test]
fn frts_matches_retained_metadata_and_bad_reservations_unwind() {
    let sources = fixture::Bundle::new();
    let rom = executable_fixture();
    let artifacts = boot(&sources, &rom, ADAPTER, 3).unwrap();
    for size in [0, 4096, 0x100001, 0x200000, 0x100000] {
        reset();
        let mut p = platform();
        p.frts_size = size;
        let result = unsafe {
            AdaPreparedMemory::prepare(
                &binding(),
                &artifacts,
                inputs(p),
                HIGH_PHYSICAL,
                HIGH_DEVICE,
                4 << 20,
            )
        };
        if size != 0x100000 {
            assert_eq!(result.err(), Some(NtStatus::INVALID_PARAMETER));
            with(|s| assert_eq!((s.creates, s.destroys), (21, 21)));
        } else {
            let owner = result.unwrap();
            let meta = unsafe { owner.bytes(PreparedBuffer::Metadata) };
            let plan = owner.frts_region().unwrap().plan(&rom, 3).unwrap();
            let mut bytes = [0; 0x500];
            plan.write_image(&mut bytes).unwrap();
            assert_eq!(unsafe { owner.bytes(PreparedBuffer::FwsecFrts) }, &bytes);
            let lease = owner.hs_launch_lease(PreparedHs::FwsecFrts).unwrap();
            assert_eq!(
                lease.plan().engine(),
                nv_win_core::gpu::falcon_reset::AdaFalcon::Gsp
            );
            let imem = lease.plan().dma().imem();
            assert_eq!(
                imem.source_base() + u64::from(imem.source_offset()),
                logical(10)
            );
            let pages =
                |i: usize| u64::from(u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()));
            assert_eq!(pages(0x220) * 4096, r64(meta, 0x98));
            assert_eq!(pages(0x224) * 4096, r64(meta, 0xa0));
            assert_eq!((pages(0x220) + pages(0x224)) * 4096, r64(meta, 0xa8));
        }
        clean();
    }
}

#[test]
fn fwsec_invalid_source_and_wrong_adapter_fail_before_allocation() {
    reset();
    let sources = fixture::Bundle::new();
    let mut rom = executable_fixture();
    assert!(boot(&sources, &rom, 0, 3).is_err());
    assert!(boot(&sources, &rom, ADAPTER, u32::MAX).is_err());
    assert_eq!(
        unsafe { prepare(&boot(&sources, &rom, ADAPTER + 1, 3).unwrap()) }.err(),
        Some(NtStatus::INVALID_PARAMETER)
    );
    rom[0x424] = 1;
    assert!(boot(&sources, &rom, ADAPTER, 3).is_err());
    with(|s| assert_eq!((s.creates, s.pool_calls), (0, 0)));
    clean();
}

#[test]
fn fwsec_alias_or_late_patch_error_releases_every_owner() {
    let sources = fixture::Bundle::new();
    for alias in [true, false] {
        reset();
        let mut rom = executable_fixture();
        if alias {
            with(|s| s.alias_fwsec = true);
        } else {
            // Invalid DMEM command-buffer offset, discovered during image patching.
            rom[0x8ac + 0x100 + 0x88..0x8ac + 0x100 + 0x8c]
                .copy_from_slice(&u32::MAX.to_le_bytes());
        }
        let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
        assert_eq!(
            unsafe { prepare(&plan) }.err(),
            Some(if alias {
                NtStatus::UNSUCCESSFUL
            } else {
                NtStatus::INVALID_PARAMETER
            })
        );
        with(|s| assert_eq!((s.creates, s.destroys, s.pool_frees), (21, 21, 2)));
        clean();
    }
}

#[cfg(test)]
mod prefix {
    use super::*;
    use nv_win_abi::NvStatus;
    use nv_win_core::gpu::{
        ada_hs_role::{RoleOutcome, SCRUBBER_SCRATCH, WPR2_ADDR_HI},
        ada_wpr::FrtsError,
        falcon_dma::FalconDmaIo,
        falcon_hs::HsLimits,
        falcon_reset::{FalconResetIo, ResetBudget, GSP_BASE as G, SEC2_BASE as S},
    };
    use preparation::{AdaDmaBacking, BootSimulation, PrefixError};
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Op {
        Access,
        Clock,
        Step,
        Read(u32),
        Write(u32, u32),
    }
    use Op::*;
    #[derive(Default)]
    struct Script {
        log: Vec<Op>,
        fail: Option<usize>,
        scrubbed: bool,
        started: bool,
        stuck: bool,
        firmware_error: bool,
        deny: Option<(usize, preparation::BootAccess)>,
    }
    impl Script {
        fn record(&mut self, op: Op) -> Result<(), NvStatus> {
            self.log.push(op);
            if self.fail == Some(self.log.len() - 1) {
                Err(NvStatus::TIMEOUT)
            } else {
                Ok(())
            }
        }
    }
    impl FalconDmaIo for Script {
        fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
            self.record(Read(r))?;
            Ok(match r {
                SCRUBBER_SCRATCH => {
                    if self.scrubbed {
                        3 << 29
                    } else {
                        0
                    }
                }
                0x1438 => {
                    if self.firmware_error {
                        7 << 16
                    } else {
                        0
                    }
                }
                WPR2_ADDR_HI => 0x10,
                0x1fa824 => 0x017fe000,
                r if [G + 0xf4, S + 0xf4].contains(&r) => 0x80000000,
                r if [G + 0x118, S + 0x118].contains(&r) => 2,
                r if r == G + 0x100 => {
                    if self.started && !self.stuck {
                        16
                    } else {
                        0
                    }
                }
                r if r == S + 0x100 => {
                    if self.scrubbed {
                        16
                    } else {
                        0
                    }
                }
                r if [
                    G + 0x3c0,
                    S + 0x3c0,
                    G + 0x624,
                    S + 0x624,
                    G + 0x600,
                    S + 0x600,
                ]
                .contains(&r) =>
                {
                    0
                }
                _ => panic!("unexpected read {r:x}"),
            })
        }
        fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
            assert!(![G + 0x40, G + 0x44, S + 0x40, S + 0x44].contains(&r));
            self.record(Write(r, v))?;
            if r == G + 0x100 {
                assert_eq!(v, 2);
                self.started = true;
            }
            if r == S + 0x100 {
                assert_eq!(v, 2);
                self.scrubbed = true;
            }
            Ok(())
        }
    }
    impl FalconResetIo for Script {
        fn now_us(&mut self) -> Result<u64, NvStatus> {
            self.record(Clock)?;
            Ok(0)
        }
        fn poll_step(&mut self) -> Result<(), NvStatus> {
            self.record(Step)
        }
    }
    impl BootSimulation for Script {
        fn access(&mut self) -> Result<preparation::BootAccess, NvStatus> {
            self.record(Access)?;
            if let Some((index, state)) = self.deny {
                if self.log.iter().filter(|op| **op == Access).count() == index {
                    return Ok(state);
                }
            }
            Ok(preparation::BootAccess {
                virtualized: false,
                gsp_client: true,
                full_chip_reset: false,
            })
        }
    }
    fn run(io: &mut Script) -> Result<RoleOutcome, PrefixError> {
        reset();
        let sources = fixture::Bundle::new();
        let rom = executable_fixture();
        let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
        let mut backing = AdaDmaBacking::retain(unsafe { prepare(&plan) }.unwrap()).unwrap();
        let budget = ResetBudget::new(100, 4).unwrap();
        let limits = HsLimits::new(4, 100, 4).unwrap();
        let result = backing.simulate_normal_prefix(io, 0x194, budget, limits);
        let count = io.log.len();
        assert!(matches!(
            backing.simulate_normal_prefix(io, 0x194, budget, limits),
            Err(PrefixError::AlreadyAttempted)
        ));
        assert_eq!(io.log.len(), count);
        with(|s| assert_eq!((s.objects.len(), s.destroys, s.pool_frees), (21, 0, 0)));
        // Host-only transport has no outstanding device access.
        drop(unsafe { backing.into_quiescent() });
        clean();
        result.map(|(role, _)| role)
    }
    #[test]
    fn normal_prefix_stops_at_every_failed_operation() {
        for skip in [false, true] {
            let mut ok = Script {
                scrubbed: skip,
                ..Default::default()
            };
            assert_eq!(matches!(run(&mut ok).unwrap(), RoleOutcome::Skipped), skip);
            let checkpoints:Vec<_>=ok.log.iter().copied().filter(|op|matches!(op,Access|Read(SCRUBBER_SCRATCH))||matches!(*op,Write(r,_) if [S+0x3c0,G+0x3c0,S+0x100,G+0x100].contains(&r))).collect();
            let mut expected = vec![Access, Read(SCRUBBER_SCRATCH)];
            if !skip {
                expected.extend([
                    Write(S + 0x3c0, 1),
                    Write(S + 0x3c0, 0),
                    Write(S + 0x100, 2),
                    Read(SCRUBBER_SCRATCH),
                ]);
            }
            expected.extend([
                Access,
                Write(G + 0x3c0, 1),
                Write(G + 0x3c0, 0),
                Access,
                Write(G + 0x100, 2),
            ]);
            assert_eq!(checkpoints, expected);
            assert!(ok
                .log
                .ends_with(&[Read(0x1438), Read(WPR2_ADDR_HI), Read(0x1fa824)]));
            for i in 0..ok.log.len() {
                let mut io = Script {
                    fail: Some(i),
                    scrubbed: skip,
                    ..Default::default()
                };
                assert!(run(&mut io).is_err(), "operation {i}");
                assert_eq!(io.log, ok.log[..=i]);
            }
            println!("scrubber skip={skip}, injected {} failures", ok.log.len());
        }
    }
    #[test]
    fn eligibility_is_rechecked_before_each_engine_phase() {
        use preparation::BootAccess;
        let valid = BootAccess {
            virtualized: false,
            gsp_client: true,
            full_chip_reset: false,
        };
        for index in 1..=3 {
            for (access, status) in [
                (
                    BootAccess {
                        virtualized: true,
                        ..valid
                    },
                    NvStatus::NOT_SUPPORTED,
                ),
                (
                    BootAccess {
                        gsp_client: false,
                        ..valid
                    },
                    NvStatus::NOT_SUPPORTED,
                ),
                (
                    BootAccess {
                        full_chip_reset: true,
                        ..valid
                    },
                    nv_win_core::gpu::ada_hs_role::GPU_IN_FULLCHIP_RESET,
                ),
            ] {
                let mut io = Script {
                    deny: Some((index, access)),
                    ..Default::default()
                };
                assert!(matches!(run(&mut io),Err(PrefixError::Access(e)) if e==status));
                assert_eq!(io.log.last(), Some(&Access));
                assert_eq!(io.log.iter().filter(|op| **op == Access).count(), index);
                assert!(!io.started);
            }
        }
    }
    #[test]
    fn halt_timeout_and_fwsec_error_stop_before_wpr() {
        let mut io = Script {
            stuck: true,
            ..Default::default()
        };
        assert!(matches!(run(&mut io),Err(PrefixError::Fwsec(e)) if e.status==NvStatus::TIMEOUT));
        assert!(!io.log.contains(&Read(0x1438)));
        let mut io = Script {
            firmware_error: true,
            ..Default::default()
        };
        assert!(matches!(
            run(&mut io),
            Err(PrefixError::Completion(FrtsError::Firmware(7)))
        ));
        assert_eq!(io.log.last(), Some(&Read(0x1438)));
    }
}

#[test]
fn last_queue_page_aliases_release_all_owners() {
    let sources = fixture::Bundle::new();
    let rom = executable_fixture();
    let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
    for alias in [
        logical(1),
        logical(3) + 0x20_0000,
        logical(10),
        logical(11),
        logical(14) + 0x82000,
        logical(20),
        logical(21),
    ] {
        reset();
        with(|s| s.queue_alias = Some(alias));
        assert_eq!(
            unsafe { prepare(&plan) }.err(),
            Some(NtStatus::UNSUCCESSFUL)
        );
        clean();
        with(|s| assert_eq!((s.destroys, s.pool_frees), (21, 2)));
    }
}

#[test]
fn normal_profile_and_exact_budget_checked_before_allocation() {
    reset();
    let sources = fixture::Bundle::new();
    let rom = executable_fixture();
    let plan = boot(&sources, &rom, ADAPTER, 3).unwrap();
    let owner = unsafe { prepare(&plan) }.unwrap();
    let cost = with(|s| {
        s.objects.values().map(|o| o.bytes).sum::<usize>()
            + s.pool.values().map(|p| p.1).sum::<usize>()
    });
    drop(owner);
    clean();
    let attempt = |input, budget| unsafe {
        AdaPreparedMemory::prepare(&binding(), &plan, input, HIGH_PHYSICAL, HIGH_DEVICE, budget)
    };
    for n in 0..4 {
        reset();
        let mut input = inputs(platform());
        match n {
            0 => input.args.secure_ai = true,
            1 => input.args.confidential_compute = true,
            2 => input.args.paging_config = 32,
            _ => (),
        }
        assert_eq!(
            attempt(input, cost - usize::from(n == 3)).err(),
            Some(match n {
                0 | 1 => NtStatus::NOT_SUPPORTED,
                2 => NtStatus::INVALID_PARAMETER,
                _ => NtStatus::INSUFFICIENT_RESOURCES,
            })
        );
        with(|s| assert_eq!((s.creates, s.pool_calls), (0, 0)));
    }
    let mut input = inputs(platform());
    input.logging = false;
    input.platform.paging_config = 32;
    input.args.paging_config = 32;
    let owner = attempt(input, cost).unwrap();
    let table = unsafe { owner.bytes(PreparedBuffer::LibosTable) };
    for i in 0..8 {
        assert_eq!(r64(table, i * 32 + 16), 0);
    }
    assert_eq!(r64(unsafe { owner.bytes(PreparedBuffer::RmArgs) }, 8), 0);
    drop(owner);
    clean();
}

#[cfg(test)]
mod device_lifetime {
    use super::nt::*;
    use core::cell::Cell;
    use core::mem::size_of;
    use nv_win_abi::NtStatus;
    use nv_win_core::wddm_state::{WddmState, MAX_WDDM_DEVICES};
    struct WddmAdapterContext {
        state_lock: Lock,
        wddm_state: WddmState,
    }
    struct Lock(Cell<usize>);
    struct Guard;
    std::thread_local! {static HELD: Cell<bool> =const {Cell::new(false)};}
    pub fn unlocked() {
        HELD.with(|v| assert!(!v.get()));
    }
    impl Lock {
        unsafe fn lock_raise_to_dpc(&self) -> Guard {
            HELD.with(|v| assert!(!v.replace(true)));
            self.0.set(self.0.get() + 1);
            Guard
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            HELD.with(|v| assert!(v.replace(false)));
        }
    }
    include!("device_callbacks.rs");
    #[test]
    fn successful_and_failed_device_creation_balance_locks_and_handles() {
        super::reset();
        let mut ctx = WddmAdapterContext {
            state_lock: Lock(Cell::new(0)),
            wddm_state: WddmState::new(),
        };
        let raw = core::ptr::addr_of_mut!(ctx).cast();
        let mut arg: DxgkArgCreateDevice = unsafe { core::mem::zeroed() };
        super::with(|s| s.pool_failure = Some(1));
        assert_eq!(
            unsafe { dxgk_ddi_create_device(raw, &mut arg) },
            NtStatus::INSUFFICIENT_RESOURCES.raw()
        );
        assert!(arg.h_device.is_null());
        assert_eq!(ctx.state_lock.0.get(), 2);
        let mut handles = Vec::new();
        for _ in 0..MAX_WDDM_DEVICES {
            assert_eq!(unsafe { dxgk_ddi_create_device(raw, &mut arg) }, 0);
            handles.push(arg.h_device);
        }
        assert_ne!(unsafe { dxgk_ddi_create_device(raw, &mut arg) }, 0);
        for handle in handles {
            assert_eq!(unsafe { dxgk_ddi_destroy_device(handle) }, 0);
        }
        unlocked();
        assert_eq!(ctx.state_lock.0.get(), 3 + 2 * MAX_WDDM_DEVICES);
        super::clean();
    }
}
