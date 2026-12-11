// Host-only harness for the actual kernel PCI boundary, not a second MMIO model.
// The Python runner injects the unmodified NT data declarations beside this file.
#[allow(non_snake_case, dead_code)]
mod nt {
    include!("nt_data.rs");
    pub type Pvoid = *mut core::ffi::c_void;
    use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

    pub static MEMORY: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(core::ptr::null_mut());
    pub static MAP_CALLS: AtomicUsize = AtomicUsize::new(0);
    pub static UNMAP_CALLS: AtomicUsize = AtomicUsize::new(0);
    pub static LENGTH: AtomicUsize = AtomicUsize::new(0);
    pub static FLAGS: AtomicUsize = AtomicUsize::new(0);

    pub unsafe extern "system" fn MmMapIoSpaceEx(_: u64, length: usize, flags: u32) -> Pvoid {
        MAP_CALLS.fetch_add(1, Ordering::SeqCst);
        LENGTH.store(length, Ordering::SeqCst);
        FLAGS.store(flags as usize, Ordering::SeqCst);
        MEMORY.load(Ordering::SeqCst)
    }

    pub unsafe extern "system" fn MmUnmapIoSpace(base: Pvoid, length: usize) {
        assert_eq!(base, MEMORY.load(Ordering::SeqCst));
        assert_eq!(length, LENGTH.load(Ordering::SeqCst));
        UNMAP_CALLS.fetch_add(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::{nt, pci};
    use nv_win_abi::wddm::PciResourceBar;
    use nv_win_core::gpu::MmioAccess;
    use std::sync::atomic::Ordering;

    fn reset() {
        nt::MEMORY.store(core::ptr::null_mut(), Ordering::SeqCst);
        nt::MAP_CALLS.store(0, Ordering::SeqCst);
        nt::UNMAP_CALLS.store(0, Ordering::SeqCst);
    }

    fn bar(address: u64, size: u64) -> PciResourceBar {
        PciResourceBar {
            physical_address: address,
            size,
            ..Default::default()
        }
    }

    #[test]
    fn mapped_register_access_preserves_canaries_and_rejects_unaligned_offsets() {
        reset();
        let mut absent = pci::MappedBar0::unmapped();
        assert_eq!(absent.read32(0), u32::MAX);
        absent.write32(0, 0);
        let mut storage = vec![0x55aa55aa_u32; 1026];
        nt::MEMORY.store(
            unsafe { storage.as_mut_ptr().add(1).cast() },
            Ordering::SeqCst,
        );
        let mut map = unsafe { pci::MappedBar0::map(bar(0x1000_0000, 4096)) }.unwrap();
        for offset in (0..4096).step_by(4) {
            map.write32(offset, offset ^ 0xabc00000);
            assert_eq!(map.read32(offset), offset ^ 0xabc00000);
        }
        let snapshot = storage.clone();
        // Every unaligned byte offset, including accesses crossing the end.
        for offset in (0..4100).filter(|offset| offset & 3 != 0) {
            assert_eq!(map.read32(offset), u32::MAX);
            map.write32(offset, 0);
        }
        for offset in [4096, 4100, u32::MAX - 3, u32::MAX] {
            assert_eq!(map.read32(offset), u32::MAX);
            map.write32(offset, 0);
        }
        assert_eq!(storage, snapshot);
        assert_eq!(storage[0], 0x55aa55aa);
        assert_eq!(storage[1025], 0x55aa55aa);
        unsafe {
            map.unmap();
            map.unmap();
        }
        assert_eq!(nt::UNMAP_CALLS.load(Ordering::SeqCst), 1);
        assert_eq!(map.read32(0), u32::MAX);
        map.write32(0, 0);
        assert_eq!(storage, snapshot);
    }

    #[test]
    fn mapping_validates_geometry_and_os_failures_and_caps_the_aperture() {
        reset();
        for resource in [bar(0, 4096), bar(0x1000_0000, 4095), bar(0x1000_0001, 4096)] {
            assert!(unsafe { pci::MappedBar0::map(resource) }.is_none());
        }
        assert_eq!(nt::MAP_CALLS.load(Ordering::SeqCst), 0);
        assert!(unsafe { pci::MappedBar0::map(bar(0x1000_0000, 4096)) }.is_none());
        assert_eq!(nt::MAP_CALLS.load(Ordering::SeqCst), 1);
        let mut storage = 0_u32;
        nt::MEMORY.store(core::ptr::addr_of_mut!(storage).cast(), Ordering::SeqCst);
        // Only map/unmap is tested here; this mock does not allocate 16 MiB.
        let mut map = unsafe { pci::MappedBar0::map(bar(0x1000_0000, 1_u64 << 35)) }.unwrap();
        assert_eq!(nt::LENGTH.load(Ordering::SeqCst), 0x0100_0000);
        assert_eq!(nt::FLAGS.load(Ordering::SeqCst), 0x204);
        unsafe { map.unmap() };
    }

    #[repr(C)]
    struct ResourceFixture {
        count: u32,
        interface_type: u32,
        bus_number: u32,
        version: u16,
        revision: u16,
        partial_count: u32,
        descriptors: [nt::CmPartialResourceDescriptor; 4],
    }

    #[test]
    fn translated_resources_decode_actual_packed_stride_and_large_memory_lengths() {
        reset();
        for (flags, shift) in [(0x0200, 8), (0x0400, 16), (0x0800, 32)] {
            let descriptor = |kind, start, length, flags| nt::CmPartialResourceDescriptor {
                r#type: kind,
                share_disposition: 0,
                flags,
                start,
                length,
                _reserved: 0,
            };
            let mut fixture = ResourceFixture {
                count: 1,
                interface_type: 5,
                bus_number: 0,
                version: 1,
                revision: 1,
                partial_count: 4,
                descriptors: [
                    descriptor(2, 0, 0, 0),
                    descriptor(3, 0x1000_0000, 0x0100_0000, 0),
                    descriptor(7, 0x1_0000_0000, 0xffff_ffff, flags),
                    descriptor(3, 0x2000_0000, 4096, 0),
                ],
            };
            let pointer = core::ptr::addr_of!(fixture).cast::<nt::CmResourceList>();
            let (a, b, c) = unsafe { pci::extract_all_bars_from_cm_resource_list(pointer) };
            assert_eq!(
                (a.physical_address, a.size, a.bar_index),
                (0x1000_0000, 0x0100_0000, 0)
            );
            assert_eq!(
                (b.physical_address, b.size, b.bar_index),
                (0x1_0000_0000, u64::from(u32::MAX) << shift, 1)
            );
            assert_eq!(
                (c.physical_address, c.size, c.bar_index),
                (0x2000_0000, 4096, 2)
            );
            fixture.partial_count = 0;
            let pointer = core::ptr::addr_of!(fixture).cast::<nt::CmResourceList>();
            assert_eq!(
                unsafe { pci::extract_bars_from_cm_resource_list(pointer) },
                (PciResourceBar::default(), PciResourceBar::default())
            );
        }
        assert_eq!(
            unsafe { pci::extract_bars_from_cm_resource_list(core::ptr::null()) },
            (PciResourceBar::default(), PciResourceBar::default())
        );
        assert_eq!(nt::MAP_CALLS.load(Ordering::SeqCst), 0);
    }
}
