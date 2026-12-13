//! WDDM 3.x physical-memory objects and logical ADLs, for boot preparation.
//! Contracts: Microsoft WDK 10.0.26100 and IOMMU DMA remapping documentation.
//! No MmGetPhysicalAddress fallback, MMIO, submission or firmware execution.
//! The native startup path does not call this boundary yet.

use crate::nt::{Handle, NtStatusRaw, Pvoid};
use core::{mem, ptr};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::gsp_boot::PageRun;

pub const PHYSICAL_MEMORY_MDL: u32 = 0;
pub const PHYSICAL_MEMORY_CONTIGUOUS: u32 = 1;
pub const ACCESS_KERNEL_MODE: u32 = 0;
pub const MM_FULLY_REQUIRED: u32 = 4;
pub const ADL_REQUIRE_CONTIGUOUS: u32 = 1;
pub const ADL_PREFER_CONTIGUOUS: u32 = 2;
pub const ADL_CONTIGUOUS: u32 = 1;

#[repr(C)]
pub struct CreateMemoryArgs {
    pub adapter: Handle,
    pub size: usize,
    pub context: usize,
    pub memory_type: u32,
    pub cache_type: u32,
    /// Native union storage. MDL uses three addresses and Flags in low u32 of
    /// word 3; ContiguousMemory uses its first three addresses.
    pub properties: [u64; 4],
    pub physical_object: Handle,
    pub adapter_object: Handle,
}
#[repr(C)]
pub struct DestroyMemoryArgs {
    pub physical_object: Handle,
    pub adapter_object: Handle,
}
#[repr(C)]
pub struct CloseAdapterArgs {
    pub adapter_object: Handle,
}
#[repr(C)]
pub struct MapMemoryArgs {
    pub physical_object: Handle,
    pub access_mode: u32,
    pub offset: usize,
    pub size: usize,
    pub mapped_address: Pvoid,
}
#[repr(C)]
pub struct UnmapMemoryArgs {
    pub physical_object: Handle,
    pub base_address: Pvoid,
    pub size: usize,
}
#[repr(C)]
pub struct AllocateAdlArgs {
    pub adapter_object: Handle,
    pub offset: usize,
    pub size: usize,
    pub flags: u32,
    pub adl: *mut AddressDescriptorList,
}
#[repr(C)]
pub struct FreeAdlArgs {
    pub adapter_object: Handle,
    pub adl: *mut AddressDescriptorList,
}
#[repr(C)]
pub struct AddressDescriptorList {
    pub page_count: u32,
    pub flags: u32,
    /// BasePageNumber when Contiguous, otherwise the native page-array pointer.
    pub page_data: usize,
}

/// Callbacks must originate from the negotiated native DXGKRNL_INTERFACE.
/// Capturing/retaining that interface and adapter lifetime is a caller obligation;
/// these are not extracted from the miniport's older truncated interface copy.
#[derive(Clone, Copy)]
pub struct MemoryCallbacks {
    pub create: Option<unsafe extern "system" fn(*mut CreateMemoryArgs) -> NtStatusRaw>,
    pub destroy: Option<unsafe extern "system" fn(*const DestroyMemoryArgs)>,
    pub map: Option<unsafe extern "system" fn(*mut MapMemoryArgs) -> NtStatusRaw>,
    pub unmap: Option<unsafe extern "system" fn(*const UnmapMemoryArgs)>,
    pub allocate_adl: Option<unsafe extern "system" fn(*mut AllocateAdlArgs) -> NtStatusRaw>,
    pub free_adl: Option<unsafe extern "system" fn(*const FreeAdlArgs)>,
    pub close_adapter: Option<unsafe extern "system" fn(*const CloseAdapterArgs)>,
}
#[derive(Clone, Copy, Debug)]
#[repr(u32)]
pub enum CachePolicy {
    NonCached = 0,
    Cached = 1,
    WriteCombined = 2,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocationKind {
    Pages,
    Contiguous,
}

/// Owns a CPU view and GPU logical mapping of one physical-memory object.
/// It is not Send/Sync and has no implicit GPU submission/readiness operation.
pub struct WddmMemory {
    // Copy function pointers, so an owner can be stored in its adapter context
    // without borrowing that context's callback-table storage. The underlying
    // adapter and callback code must still outlive the allocation.
    callbacks: MemoryCallbacks,
    physical_object: Handle,
    adapter_object: Handle,
    mapping_base: Pvoid,
    mapping_size: usize,
    data_offset: usize,
    adl: *mut AddressDescriptorList,
    logical_len: usize,
    capacity: usize,
}
impl WddmMemory {
    /// # Safety
    /// Use genuine WDDM 3.x callbacks and a live compatible adapter. Allocate,
    /// access and drop at PASSIVE_LEVEL, with the adapter/callbacks valid until
    /// Drop completes. No GPU may reference these pages during construction or
    /// release; if a caller exposes logical addresses to hardware, it must prove
    /// DMA quiescence before release. This API cannot establish that proof.
    #[inline(never)]
    pub unsafe fn allocate(
        callbacks: &MemoryCallbacks,
        adapter: Handle,
        bytes: usize,
        highest_physical: u64,
        highest_device: u64,
        cache: CachePolicy,
        kind: AllocationKind,
    ) -> Result<Self, NtStatus> {
        if adapter.is_null()
            || bytes == 0
            || highest_physical > i64::MAX as u64
            || callbacks.create.is_none()
            || callbacks.destroy.is_none()
            || callbacks.map.is_none()
            || callbacks.unmap.is_none()
            || callbacks.allocate_adl.is_none()
            || callbacks.free_adl.is_none()
            || callbacks.close_adapter.is_none()
        {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let capacity = bytes.checked_add(4095).ok_or(NtStatus::INVALID_PARAMETER)? & !4095;
        if capacity > isize::MAX as usize || capacity / 4096 > u32::MAX as usize {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let mut owner = Self {
            callbacks: *callbacks,
            physical_object: ptr::null_mut(),
            adapter_object: ptr::null_mut(),
            mapping_base: ptr::null_mut(),
            mapping_size: 0,
            data_offset: 0,
            adl: ptr::null_mut(),
            logical_len: bytes,
            capacity,
        };
        let mut create = CreateMemoryArgs {
            adapter,
            size: capacity,
            context: 0,
            memory_type: if kind == AllocationKind::Pages {
                PHYSICAL_MEMORY_MDL
            } else {
                PHYSICAL_MEMORY_CONTIGUOUS
            },
            cache_type: cache as u32,
            properties: [
                0,
                highest_physical,
                0,
                if kind == AllocationKind::Pages {
                    u64::from(MM_FULLY_REQUIRED)
                } else {
                    0
                },
            ],
            physical_object: ptr::null_mut(),
            adapter_object: ptr::null_mut(),
        };
        let status = unsafe { (callbacks.create.unwrap())(&mut create) };
        if status < 0 {
            return Err(NtStatus(status));
        }
        // Output handles are valid on success under the Dxgkrnl contract.
        owner.physical_object = create.physical_object;
        owner.adapter_object = create.adapter_object;
        if owner.physical_object.is_null() || owner.adapter_object.is_null() {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        let mut mapping = MapMemoryArgs {
            physical_object: owner.physical_object,
            access_mode: ACCESS_KERNEL_MODE,
            offset: 0,
            size: capacity,
            mapped_address: ptr::null_mut(),
        };
        let status = unsafe { (callbacks.map.unwrap())(&mut mapping) };
        if status < 0 {
            return Err(NtStatus(status));
        }
        owner.mapping_base = mapping.mapped_address;
        owner.mapping_size = mapping.size;
        owner.data_offset = mapping.offset;
        if owner.mapping_base.is_null()
            || mapping.size > isize::MAX as usize
            || mapping
                .offset
                .checked_add(capacity)
                .is_none_or(|end| end > mapping.size)
            || (mapping.mapped_address as usize)
                .checked_add(mapping.size)
                .is_none()
        {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        let mut adl = AllocateAdlArgs {
            adapter_object: owner.adapter_object,
            offset: 0,
            size: capacity,
            flags: if kind == AllocationKind::Contiguous {
                ADL_REQUIRE_CONTIGUOUS
            } else {
                ADL_PREFER_CONTIGUOUS
            },
            adl: ptr::null_mut(),
        };
        let status = unsafe { (callbacks.allocate_adl.unwrap())(&mut adl) };
        if status < 0 {
            return Err(NtStatus(status));
        }
        owner.adl = adl.adl;
        if owner.adl.is_null()
            || !(owner.adl as usize).is_multiple_of(mem::align_of::<AddressDescriptorList>())
        {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        let descriptor = unsafe { &*owner.adl };
        if descriptor.page_count as usize != capacity / 4096
            || descriptor.flags & !ADL_CONTIGUOUS != 0
            || (kind == AllocationKind::Contiguous && descriptor.flags & ADL_CONTIGUOUS == 0)
        {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        if descriptor.flags & ADL_CONTIGUOUS == 0
            && (descriptor.page_data == 0
                || !descriptor
                    .page_data
                    .is_multiple_of(mem::align_of::<usize>())
                || descriptor
                    .page_data
                    .checked_add(capacity / 4096 * mem::size_of::<usize>())
                    .is_none())
        {
            return Err(NtStatus::UNSUCCESSFUL);
        }
        for index in 0..capacity / 4096 {
            let address = owner.page_address(index).ok_or(NtStatus::UNSUCCESSFUL)?;
            if address
                .checked_add(4095)
                .is_none_or(|end| end > highest_device)
            {
                return Err(NtStatus::UNSUCCESSFUL);
            }
        }
        // Keep initialization scalar and confined to the returned data window,
        // preserving any prefix/suffix introduced by CPU view alignment.
        for index in 0..capacity {
            unsafe {
                ptr::write_volatile(
                    owner
                        .mapping_base
                        .cast::<u8>()
                        .add(owner.data_offset + index),
                    0,
                )
            };
        }
        Ok(owner)
    }
    pub const fn len(&self) -> usize {
        self.logical_len
    }
    pub const fn is_empty(&self) -> bool {
        self.logical_len == 0
    }
    pub const fn capacity(&self) -> usize {
        self.capacity
    }
    fn page_address(&self, index: usize) -> Option<u64> {
        if self.adl.is_null() || index >= self.capacity / 4096 {
            return None;
        }
        let adl = unsafe { &*self.adl };
        let page = if adl.flags & ADL_CONTIGUOUS != 0 {
            adl.page_data.checked_add(index)?
        } else {
            unsafe { *(adl.page_data as *const usize).add(index) }
        };
        (page as u64).checked_mul(4096)
    }
    /// Emits coalesced logical runs. Too-small output is rejected before writes.
    /// These addresses come exclusively from the ADL, never CPU physical pages.
    pub fn page_runs(&self, output: &mut [PageRun]) -> Result<usize, NtStatus> {
        let mut required = 0;
        let mut previous = None;
        for index in 0..self.capacity / 4096 {
            let address = self.page_address(index).ok_or(NtStatus::UNSUCCESSFUL)?;
            if previous.and_then(|a: u64| a.checked_add(4096)) != Some(address) {
                required += 1;
            }
            previous = Some(address);
        }
        if output.len() < required {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let mut count = 0;
        for index in 0..self.capacity / 4096 {
            let address = self.page_address(index).ok_or(NtStatus::UNSUCCESSFUL)?;
            if count > 0
                && output[count - 1].dma.checked_add(output[count - 1].bytes) == Some(address)
            {
                output[count - 1].bytes += 4096;
            } else {
                output[count] = PageRun::new(address, 4096);
                count += 1;
            }
        }
        Ok(count)
    }
    /// # Safety
    /// No concurrent device/CPU write may race this CPU view. Mappings and
    /// storage remain exclusively owned for the borrow's duration.
    pub unsafe fn storage(&self) -> &[u8] {
        if self.capacity == 0 {
            &[]
        } else {
            unsafe {
                core::slice::from_raw_parts(
                    self.mapping_base.cast::<u8>().add(self.data_offset),
                    self.capacity,
                )
            }
        }
    }
    /// # Safety
    /// Caller must exclude all GPU/CPU access for this mutable borrow.
    pub unsafe fn storage_mut(&mut self) -> &mut [u8] {
        if self.capacity == 0 {
            &mut []
        } else {
            unsafe {
                core::slice::from_raw_parts_mut(
                    self.mapping_base.cast::<u8>().add(self.data_offset),
                    self.capacity,
                )
            }
        }
    }
    /// # Safety
    /// PASSIVE_LEVEL; callbacks/adapter live and all GPU DMA quiescent. Idempotent.
    pub unsafe fn close(&mut self) {
        let adl = mem::replace(&mut self.adl, ptr::null_mut());
        if !adl.is_null() {
            unsafe {
                (self.callbacks.free_adl.unwrap())(&FreeAdlArgs {
                    adapter_object: self.adapter_object,
                    adl,
                })
            };
        }
        let base = mem::replace(&mut self.mapping_base, ptr::null_mut());
        if !base.is_null() {
            unsafe {
                (self.callbacks.unmap.unwrap())(&UnmapMemoryArgs {
                    physical_object: self.physical_object,
                    base_address: base,
                    size: self.mapping_size,
                })
            };
        }
        let physical = mem::replace(&mut self.physical_object, ptr::null_mut());
        if !physical.is_null() {
            unsafe {
                (self.callbacks.destroy.unwrap())(&DestroyMemoryArgs {
                    physical_object: physical,
                    adapter_object: self.adapter_object,
                })
            };
        } else if !self.adapter_object.is_null() {
            // A malformed success can expose an adapter object without a PMO.
            // Release that known handle without passing a null PMO to Destroy.
            unsafe {
                (self.callbacks.close_adapter.unwrap())(&CloseAdapterArgs {
                    adapter_object: self.adapter_object,
                })
            };
        }
        self.adapter_object = ptr::null_mut();
        self.mapping_size = 0;
        self.data_offset = 0;
        self.logical_len = 0;
        self.capacity = 0;
    }
}
impl Drop for WddmMemory {
    fn drop(&mut self) {
        unsafe { self.close() };
    }
}
