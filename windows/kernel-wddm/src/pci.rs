//! PCIe BAR0/BAR1 resource translation and volatile MMIO implementation of `nv_win_core::gpu::MmioAccess`.

use crate::nt::{
    CmResourceList, MmMapIoSpaceEx, MmUnmapIoSpace, Pvoid, CM_RESOURCE_TYPE_MEMORY,
    CM_RESOURCE_TYPE_MEMORY_LARGE, PAGE_NOCACHE, PAGE_READWRITE,
};
use core::sync::atomic::{compiler_fence, fence, Ordering};
use nv_win_abi::{wddm::PciResourceBar, NvStatus};
use nv_win_core::gpu::MmioAccess;

/// Uncached BAR0 MMIO mapping owned by `WddmAdapterContext`.
pub struct MappedBar0 {
    base: *mut u8,
    size: usize,
}

impl MappedBar0 {
    pub const fn unmapped() -> Self {
        Self {
            base: core::ptr::null_mut(),
            size: 0,
        }
    }

    /// Maps a PCI memory BAR uncached via `MmMapIoSpaceEx`.
    /// # Safety
    /// `bar` must describe an OS-assigned translated device memory resource owned
    /// by this adapter, with appropriate exclusive access. Call at <= DISPATCH_LEVEL.
    /// Keep the device/resource live until unmap and serialize MMIO users.
    pub unsafe fn map(bar: PciResourceBar) -> Option<Self> {
        let map_len = (bar.size as usize).min(0x0100_0000);
        if map_len < 0x1000 || bar.physical_address == 0 || bar.physical_address & 3 != 0 {
            return None;
        }
        let va: Pvoid =
            unsafe { MmMapIoSpaceEx(bar.physical_address, map_len, PAGE_READWRITE | PAGE_NOCACHE) };
        if va.is_null() {
            return None;
        }
        Some(Self {
            base: va.cast::<u8>(),
            size: map_len,
        })
    }

    pub(crate) fn contains_word(&self, offset: u32) -> bool {
        !self.base.is_null()
            && self.base as usize & 3 == 0
            && offset & 3 == 0
            && (offset as usize)
                .checked_add(4)
                .is_some_and(|end| end <= self.size)
    }

    /// Checked AMD64 READ_REGISTER_ULONG contract: compiler RW barrier before
    /// the volatile load. Mapping/device lifetime is established by unsafe map.
    pub fn read32_checked(&self, offset: u32) -> Result<u32, NvStatus> {
        if !self.contains_word(offset) {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        compiler_fence(Ordering::SeqCst);
        Ok(unsafe { core::ptr::read_volatile(self.base.add(offset as usize).cast::<u32>()) })
    }

    /// Checked AMD64 WRITE_REGISTER_ULONG contract: volatile store followed by
    /// a full memory fence (WDK FastFence). Does not prove posted-write delivery.
    pub fn write32_checked(&mut self, offset: u32, value: u32) -> Result<(), NvStatus> {
        if !self.contains_word(offset) {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        unsafe { core::ptr::write_volatile(self.base.add(offset as usize).cast::<u32>(), value) };
        fence(Ordering::SeqCst);
        Ok(())
    }

    /// # Safety
    /// Call at <= DISPATCH_LEVEL after all CPU/MMIO users of this mapping have
    /// stopped. The mapping must still belong to this object and no teardown may race.
    pub unsafe fn unmap(&mut self) {
        if !self.base.is_null() && self.size != 0 {
            unsafe { MmUnmapIoSpace(self.base.cast(), self.size) };
            self.base = core::ptr::null_mut();
            self.size = 0;
        }
    }
}

impl MmioAccess for MappedBar0 {
    fn read32(&self, offset: u32) -> u32 {
        self.read32_checked(offset).unwrap_or(u32::MAX)
    }
    fn write32(&mut self, offset: u32, value: u32) {
        let _ = self.write32_checked(offset, value);
    }
}

/// Extracts the first three PCI memory BARs (BAR0 MMIO registers, BAR1 framebuffer aperture,
/// BAR2/BAR3 instance memory aperture) from a Windows PnP `CM_RESOURCE_LIST`.
/// # Safety
/// `list` must be null or a live OS-translated CM_RESOURCE_LIST, including the
/// first full descriptor and every counted partial descriptor accessed (up to
/// 32). Keep storage resident/readable and unchanged through the call.
pub unsafe fn extract_all_bars_from_cm_resource_list(
    list: *const CmResourceList,
) -> (PciResourceBar, PciResourceBar, PciResourceBar) {
    let mut bar0 = PciResourceBar::default();
    let mut bar1 = PciResourceBar::default();
    let mut bar2 = PciResourceBar::default();
    if list.is_null() {
        return (bar0, bar1, bar2);
    }

    let full_count = unsafe { (*list).count };
    if full_count == 0 {
        return (bar0, bar1, bar2);
    }

    let partial_list = unsafe { &(*list).list[0].partial_resource_list };
    let count = partial_list.count.min(32) as usize;
    let base_ptr = partial_list.partial_descriptors.as_ptr();

    let mut found = 0u32;
    for i in 0..count {
        let desc = unsafe { core::ptr::read_unaligned(base_ptr.add(i)) };
        let is_mem =
            desc.r#type == CM_RESOURCE_TYPE_MEMORY || desc.r#type == CM_RESOURCE_TYPE_MEMORY_LARGE;
        if !is_mem {
            continue;
        }
        let size = if desc.r#type == CM_RESOURCE_TYPE_MEMORY_LARGE {
            // WDK CM_RESOURCE_MEMORY_LARGE_{40,48,64} scaling bits (flags bits 9..11).
            if (desc.flags & 0x0200) != 0 {
                u64::from(desc.length) << 8
            } else if (desc.flags & 0x0400) != 0 {
                u64::from(desc.length) << 16
            } else if (desc.flags & 0x0800) != 0 {
                u64::from(desc.length) << 32
            } else {
                u64::from(desc.length)
            }
        } else {
            u64::from(desc.length)
        };

        let bar = PciResourceBar {
            bar_index: found,
            flags: u32::from(desc.flags),
            physical_address: desc.start,
            size,
        };
        if found == 0 {
            bar0 = bar;
        } else if found == 1 {
            bar1 = bar;
        } else if found == 2 {
            bar2 = bar;
            break;
        }
        found += 1;
    }

    (bar0, bar1, bar2)
}

/// Extracts the first two PCI memory BARs (BAR0 MMIO registers, BAR1 framebuffer aperture)
/// from a Windows PnP `CM_RESOURCE_LIST`.
/// # Safety
/// The pointer and resident variable-length storage must meet the requirements
/// of `extract_all_bars_from_cm_resource_list`; no concurrent mutation/free.
pub unsafe fn extract_bars_from_cm_resource_list(
    list: *const CmResourceList,
) -> (PciResourceBar, PciResourceBar) {
    let (bar0, bar1, _bar2) = unsafe { extract_all_bars_from_cm_resource_list(list) };
    (bar0, bar1)
}
