// Host-only NT allocation replacements for the unmodified driver DMA wrapper.
#[allow(non_snake_case, dead_code)]
mod nt {
    include!("nt_constants.rs");
    use std::alloc::{alloc, dealloc, Layout};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

    pub static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
    pub static FREE_CALLS: AtomicUsize = AtomicUsize::new(0);
    pub static PHYS_CALLS: AtomicUsize = AtomicUsize::new(0);
    pub static FAIL_ALLOC: AtomicBool = AtomicBool::new(false);
    pub static PHYS: AtomicU64 = AtomicU64::new(0x2_0000_0000);
    pub static CACHE: AtomicU32 = AtomicU32::new(0);
    pub static ADDRESS: AtomicUsize = AtomicUsize::new(0);
    pub static SIZE: AtomicUsize = AtomicUsize::new(0);

    pub unsafe extern "system" fn MmAllocateContiguousMemorySpecifyCache(
        size: usize,
        lowest: u64,
        highest: u64,
        boundary: u64,
        cache: u32,
    ) -> *mut core::ffi::c_void {
        ALLOC_CALLS.fetch_add(1, Ordering::SeqCst);
        assert_eq!((lowest, boundary), (0, 0));
        assert_eq!(highest, crate::dma::DEFAULT_DMA_MAX_PHYS);
        assert!(size <= 0x10000, "host test must not allocate large buffers");
        if FAIL_ALLOC.load(Ordering::SeqCst) {
            return core::ptr::null_mut();
        }
        assert_eq!(
            ADDRESS.load(Ordering::SeqCst),
            0,
            "previous allocation was not freed"
        );
        let layout = Layout::from_size_align(size + 8, 4096).unwrap();
        let pointer = unsafe { alloc(layout) };
        assert!(!pointer.is_null());
        // Dirty storage proves that the driver itself zeroes exactly the requested extent.
        unsafe { core::ptr::write_bytes(pointer, 0xa5, size + 8) };
        ADDRESS.store(pointer as usize, Ordering::SeqCst);
        SIZE.store(size, Ordering::SeqCst);
        CACHE.store(cache, Ordering::SeqCst);
        pointer.cast()
    }

    pub unsafe extern "system" fn MmGetPhysicalAddress(pointer: *mut core::ffi::c_void) -> u64 {
        assert_eq!(pointer as usize, ADDRESS.load(Ordering::SeqCst));
        PHYS_CALLS.fetch_add(1, Ordering::SeqCst);
        PHYS.load(Ordering::SeqCst)
    }

    pub unsafe extern "system" fn MmFreeContiguousMemorySpecifyCache(
        pointer: *mut core::ffi::c_void,
        size: usize,
        cache: u32,
    ) {
        assert_eq!(pointer as usize, ADDRESS.swap(0, Ordering::SeqCst));
        assert_eq!(size, SIZE.load(Ordering::SeqCst));
        assert_eq!(cache, CACHE.load(Ordering::SeqCst));
        for i in size..size + 8 {
            assert_eq!(
                unsafe { *pointer.cast::<u8>().add(i) },
                0xa5,
                "allocation guard overwritten"
            );
        }
        FREE_CALLS.fetch_add(1, Ordering::SeqCst);
        unsafe {
            dealloc(
                pointer.cast(),
                Layout::from_size_align(size + 8, 4096).unwrap(),
            )
        };
    }
}

#[cfg(test)]
mod tests {
    use super::{
        dma::{DmaAllocation, DEFAULT_DMA_MAX_PHYS},
        nt,
    };
    use std::sync::atomic::Ordering;

    fn reset() {
        assert_eq!(nt::ADDRESS.load(Ordering::SeqCst), 0);
        nt::ALLOC_CALLS.store(0, Ordering::SeqCst);
        nt::FREE_CALLS.store(0, Ordering::SeqCst);
        nt::PHYS_CALLS.store(0, Ordering::SeqCst);
        nt::FAIL_ALLOC.store(false, Ordering::SeqCst);
        nt::PHYS.store(0x2_0000_0000, Ordering::SeqCst);
    }

    #[test]
    fn zeroes_the_allocation_and_clears_public_views_after_idempotent_free() {
        reset();
        let mut allocation =
            unsafe { DmaAllocation::alloc_coherent(33, DEFAULT_DMA_MAX_PHYS) }.unwrap();
        assert_eq!(allocation.size(), 33);
        assert_eq!(allocation.phys_addr(), 0x2_0000_0000);
        assert!(!allocation.as_ptr().is_null());
        assert_eq!(allocation.as_ptr(), allocation.as_mut_ptr().cast_const());
        assert!(unsafe { allocation.as_bytes() }.iter().all(|b| *b == 0));
        unsafe { allocation.as_bytes_mut()[32] = 0x12 };
        assert_eq!(unsafe { allocation.as_bytes() }[32], 0x12);
        allocation.free();
        allocation.free();
        assert_eq!(allocation.size(), 0);
        assert_eq!(allocation.phys_addr(), 0);
        assert!(allocation.as_ptr().is_null());
        assert!(allocation.as_mut_ptr().is_null());
        assert!(unsafe { allocation.as_bytes() }.is_empty());
        assert!(unsafe { allocation.as_bytes_mut() }.is_empty());
        drop(allocation);
        assert_eq!(nt::FREE_CALLS.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn cache_modes_and_drop_keep_original_size_and_cache_policy() {
        reset();
        for (cache, size) in [
            (nt::MM_CACHED, 8191),
            (nt::MM_NON_CACHED, 8192),
            (nt::MM_WRITE_COMBINED, 8193),
        ] {
            let allocation = unsafe {
                match cache {
                    nt::MM_CACHED => DmaAllocation::alloc_coherent(size, DEFAULT_DMA_MAX_PHYS),
                    nt::MM_NON_CACHED => DmaAllocation::alloc_uncached(size, DEFAULT_DMA_MAX_PHYS),
                    _ => DmaAllocation::alloc_write_combined(size, DEFAULT_DMA_MAX_PHYS),
                }
            }
            .unwrap();
            assert_eq!(nt::CACHE.load(Ordering::SeqCst), cache);
            assert_eq!(allocation.size(), size);
            let run = allocation.as_page_run();
            assert_eq!(run.dma, allocation.phys_addr());
            assert_eq!(run.bytes, size as u64 & !0xfff);
            assert!(unsafe { allocation.as_bytes() }.iter().all(|b| *b == 0));
            drop(allocation);
        }
        assert_eq!(nt::ALLOC_CALLS.load(Ordering::SeqCst), 3);
        assert_eq!(nt::FREE_CALLS.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn invalid_extents_and_os_errors_do_not_leak_and_allow_retry() {
        reset();
        for (size, ceiling) in [
            (0, DEFAULT_DMA_MAX_PHYS),
            (usize::MAX, DEFAULT_DMA_MAX_PHYS),
            (4096, 0xfff),
        ] {
            assert!(unsafe { DmaAllocation::alloc_coherent(size, ceiling) }.is_none());
        }
        assert_eq!(nt::ALLOC_CALLS.load(Ordering::SeqCst), 0);
        nt::FAIL_ALLOC.store(true, Ordering::SeqCst);
        assert!(unsafe { DmaAllocation::alloc_coherent(4096, DEFAULT_DMA_MAX_PHYS) }.is_none());
        assert_eq!(nt::PHYS_CALLS.load(Ordering::SeqCst), 0);
        assert_eq!(nt::FREE_CALLS.load(Ordering::SeqCst), 0);
        nt::FAIL_ALLOC.store(false, Ordering::SeqCst);
        nt::PHYS.store(0, Ordering::SeqCst);
        assert!(unsafe { DmaAllocation::alloc_coherent(4096, DEFAULT_DMA_MAX_PHYS) }.is_none());
        assert_eq!(nt::FREE_CALLS.load(Ordering::SeqCst), 1);
        nt::PHYS.store(0x2_0000_0000, Ordering::SeqCst);
        drop(unsafe { DmaAllocation::alloc_coherent(4096, DEFAULT_DMA_MAX_PHYS) }.unwrap());
        assert_eq!(nt::FREE_CALLS.load(Ordering::SeqCst), 2);
        assert_eq!(nt::ADDRESS.load(Ordering::SeqCst), 0);
    }
}
