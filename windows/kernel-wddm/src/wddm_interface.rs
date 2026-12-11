//! Checked capture of WDDM memory callbacks from the original OS interface.
//! Layout is verified against complete WDK headers. No callback is invoked by
//! capture; a small cached interface prefix must never be presented as full data.

use crate::nt::{Handle, Pvoid};
use crate::wddm_memory::MemoryCallbacks;
use core::{mem::size_of, ptr};
use nv_win_abi::wddm::{
    DXGKDDI_INTERFACE_VERSION_WDDM3_0, DXGKDDI_INTERFACE_VERSION_WDDM3_1,
    DXGKDDI_INTERFACE_VERSION_WDDM3_2,
};
use nv_win_abi::NtStatus;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeInterfaceHeader {
    pub size: u32,
    pub version: u32,
    pub device_handle: Handle,
}

/// Windows x64 prefix through ClosePhysicalMemoryObject, not a complete copy.
/// The 60 preceding callback slots and every used offset are compiler-checked.
#[repr(C)]
pub struct MemoryInterfacePrefix {
    pub header: NativeInterfaceHeader,
    pub before_memory: [Pvoid; 60],
    pub create: Pvoid,
    pub destroy: Pvoid,
    pub map: Pvoid,
    pub unmap: Pvoid,
    pub allocate_adl: Pvoid,
    pub free_adl: Pvoid,
    pub open_adapter: Pvoid,
    pub close_adapter: Pvoid,
}

/// Copies adapter identity and callable pointers, independent of OS table storage.
/// Device/callback lifetime and execution context remain allocation obligations.
pub struct BoundMemoryCallbacks {
    adapter: Handle,
    callbacks: MemoryCallbacks,
}
impl BoundMemoryCallbacks {
    /// # Safety
    /// `original` must reference `available_bytes` of valid readable storage from
    /// the genuine negotiated OS interface. Used callback slots must be genuine
    /// Dxgkrnl pointers with the WDK signatures. Do not derive available_bytes
    /// from a full Size field on a truncated cached copy. This function does not
    /// validate arbitrary function addresses or extend the adapter's lifetime.
    #[inline(never)]
    pub unsafe fn capture(original: *const u8, available_bytes: usize) -> Result<Self, NtStatus> {
        if original.is_null() || available_bytes < size_of::<NativeInterfaceHeader>() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let header = unsafe { original.cast::<NativeInterfaceHeader>().read_unaligned() };
        if header.size as usize > available_bytes
            || (header.size as usize) < size_of::<NativeInterfaceHeader>()
        {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        if !matches!(
            header.version,
            DXGKDDI_INTERFACE_VERSION_WDDM3_0
                | DXGKDDI_INTERFACE_VERSION_WDDM3_1
                | DXGKDDI_INTERFACE_VERSION_WDDM3_2
        ) {
            return Err(NtStatus::NOT_SUPPORTED);
        }
        if (header.size as usize) < size_of::<MemoryInterfacePrefix>() {
            return Err(NtStatus::NOT_SUPPORTED);
        }
        if header.device_handle.is_null() {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        let view = original.cast::<MemoryInterfacePrefix>();
        // Windows x64 nullable callback/data pointers have the same pointer-sized
        // representation. Pointee signatures are checked independently by the
        // memory ABI compiler oracle; genuine OS origin is an unsafe precondition.
        macro_rules! callback {
            ($field:ident, $signature:ty) => {{
                let raw = unsafe { ptr::addr_of!((*view).$field).read_unaligned() };
                unsafe { core::mem::transmute::<Pvoid, Option<$signature>>(raw) }
            }};
        }
        let callbacks = MemoryCallbacks {
            create: callback!(
                create,
                unsafe extern "system" fn(
                    *mut crate::wddm_memory::CreateMemoryArgs,
                ) -> crate::nt::NtStatusRaw
            ),
            destroy: callback!(
                destroy,
                unsafe extern "system" fn(*const crate::wddm_memory::DestroyMemoryArgs) -> ()
            ),
            map: callback!(
                map,
                unsafe extern "system" fn(
                    *mut crate::wddm_memory::MapMemoryArgs,
                ) -> crate::nt::NtStatusRaw
            ),
            unmap: callback!(
                unmap,
                unsafe extern "system" fn(*const crate::wddm_memory::UnmapMemoryArgs) -> ()
            ),
            allocate_adl: callback!(
                allocate_adl,
                unsafe extern "system" fn(
                    *mut crate::wddm_memory::AllocateAdlArgs,
                ) -> crate::nt::NtStatusRaw
            ),
            free_adl: callback!(
                free_adl,
                unsafe extern "system" fn(*const crate::wddm_memory::FreeAdlArgs) -> ()
            ),
            close_adapter: callback!(
                close_adapter,
                unsafe extern "system" fn(*const crate::wddm_memory::CloseAdapterArgs) -> ()
            ),
        };
        if callbacks.create.is_none()
            || callbacks.destroy.is_none()
            || callbacks.map.is_none()
            || callbacks.unmap.is_none()
            || callbacks.allocate_adl.is_none()
            || callbacks.free_adl.is_none()
            || callbacks.close_adapter.is_none()
        {
            return Err(NtStatus::NOT_SUPPORTED);
        }
        Ok(Self {
            adapter: header.device_handle,
            callbacks,
        })
    }
    pub const fn adapter_handle(&self) -> Handle {
        self.adapter
    }
    pub const fn callbacks(&self) -> &MemoryCallbacks {
        &self.callbacks
    }
}
