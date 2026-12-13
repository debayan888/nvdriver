//! `nvdriver_wddm.sys` — 100% pure `#![no_std]` Rust Windows WDDM kernel-mode miniport driver.
//!
//! Windows counterpart to `nvdriver/kernel-open/`, with zero C/C++ driver code.
#![no_std]

pub mod ada_preparation;
pub mod admin;
pub mod dma;
pub mod dxgk;
pub mod falcon_io;
pub mod firmware;
pub mod gsp_session;
mod intrinsics;
pub mod laptop_boot;
pub mod nt;
pub mod pci;
pub mod sync;
pub mod wddm_interface;
pub mod wddm_memory;

use core::panic::PanicInfo;
use dxgk::initialize_miniport_driver;
use nt::{DriverObject, KeBugCheckEx, NtStatusRaw, UnicodeString, NVWIN_PANIC_BUGCHECK};

/// Kernel driver entry point (`IMAGE_SUBSYSTEM_NATIVE`, `/ENTRY:DriverEntry`).
#[unsafe(no_mangle)]
extern "system" fn DriverEntry(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
) -> NtStatusRaw {
    let directory_status = unsafe { firmware::initialize_driver_directory(driver_object) };
    if !directory_status.is_success() {
        return directory_status.raw();
    }
    let status = unsafe { initialize_miniport_driver(driver_object, registry_path) };
    if !status.is_success() {
        unsafe { firmware::release_driver_directory() };
    }
    status.raw()
}

#[panic_handler]
fn kernel_panic(info: &PanicInfo<'_>) -> ! {
    let line = info.location().map_or(0usize, |l| l.line() as usize);
    unsafe { KeBugCheckEx(NVWIN_PANIC_BUGCHECK, line, 0, 0, 0) }
}
