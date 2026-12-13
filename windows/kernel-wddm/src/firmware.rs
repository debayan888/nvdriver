//! Read-only runtime firmware loading, relative to this miniport's image directory.
//! Signed artifacts must be provisioned separately; none are bundled in the repo.

use crate::nt::{
    DriverObject, ExAllocatePool2, ExFreePoolWithTag, FileStandardInformation, Handle,
    IoGetDriverDirectory, IoStatusBlock, ObjectAttributes, Pvoid, RtlInitUnicodeString,
    UnicodeString, ZwClose, ZwCreateFile, ZwQueryInformationFile, ZwReadFile,
    DRIVER_DIRECTORY_IMAGE, FILE_ATTRIBUTE_NORMAL, FILE_NON_DIRECTORY_FILE, FILE_OPEN,
    FILE_SHARE_READ, FILE_STANDARD_INFORMATION_CLASS, FILE_SYNCHRONOUS_IO_NONALERT, GENERIC_READ,
    NVWIN_POOL_TAG, OBJ_CASE_INSENSITIVE, OBJ_KERNEL_HANDLE, POOL_FLAG_NON_PAGED,
};
use core::sync::atomic::{AtomicPtr, Ordering};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::ada_artifacts::{
    AdaArtifactBytes, AdaArtifactPlan, AdaSignatureFuses, AdaSignatureRegisters,
    ArtifactParseError, ArtifactRole,
};
use nv_win_core::gpu::ada_wpr::AdaFrtsRegion;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::fwsec::{find_fwsec_for_arch, parse_fwsec, FwsecCommand, FwsecV3Plan};
use nv_win_core::gpu::ga10x_gsp::LayoutError;
use nv_win_core::gpu::gsp_boot::driver_store_gsp_filename;

const MAX_FIRMWARE_BYTES: usize = 128 * 1024 * 1024;
const _: () = assert!(MAX_FIRMWARE_BYTES <= u32::MAX as usize);
static IMAGE_DIRECTORY: AtomicPtr<core::ffi::c_void> = AtomicPtr::new(core::ptr::null_mut());

struct OwnedHandle(Handle);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { ZwClose(self.0) };
        }
    }
}

/// Acquires DriverDirectoryImage once during DriverEntry.
///
/// # Safety
/// DriverObject must be valid. Call at PASSIVE_LEVEL in a system thread, before
/// registering callbacks. Retire the handle only after all firmware users finish.
pub unsafe fn initialize_driver_directory(driver_object: *mut DriverObject) -> NtStatus {
    if driver_object.is_null() || !IMAGE_DIRECTORY.load(Ordering::Acquire).is_null() {
        return NtStatus::INVALID_PARAMETER;
    }
    let mut handle: Handle = core::ptr::null_mut();
    let status =
        unsafe { IoGetDriverDirectory(driver_object, DRIVER_DIRECTORY_IMAGE, 0, &mut handle) };
    if status < 0 {
        return NtStatus(status);
    }
    if handle.is_null() {
        return NtStatus::UNSUCCESSFUL;
    }
    match IMAGE_DIRECTORY.compare_exchange(
        core::ptr::null_mut(),
        handle,
        Ordering::AcqRel,
        Ordering::Acquire,
    ) {
        Ok(_) => NtStatus::SUCCESS,
        Err(_) => {
            drop(OwnedHandle(handle));
            NtStatus::INVALID_PARAMETER
        }
    }
}

/// # Safety
/// Call at PASSIVE_LEVEL after all firmware users are quiescent, on entry failure
/// or unload. This closes the directory handle; it does not stop GPU DMA.
pub unsafe fn release_driver_directory() {
    let handle = IMAGE_DIRECTORY.swap(core::ptr::null_mut(), Ordering::AcqRel);
    drop(OwnedHandle(handle));
}

pub struct FirmwareBuffer {
    ptr: *mut u8,
    len: usize,
}

impl FirmwareBuffer {
    pub fn as_slice(&self) -> &[u8] {
        if self.ptr.is_null() || self.len == 0 {
            &[]
        } else {
            unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
        }
    }
}

impl Drop for FirmwareBuffer {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe { ExFreePoolWithTag(self.ptr.cast(), NVWIN_POOL_TAG) };
            self.ptr = core::ptr::null_mut();
            self.len = 0;
        }
    }
}

/// Reads a caller-selected fully qualified NT file path.
///
/// # Safety
/// The path buffer must be valid for its declared length. Call at PASSIVE_LEVEL
/// with special kernel APCs enabled; synchronous I/O must be permitted.
pub unsafe fn load_firmware_file(nt_path: &mut UnicodeString) -> Result<FirmwareBuffer, NtStatus> {
    unsafe { load_file_at(core::ptr::null_mut(), nt_path, MAX_FIRMWARE_BYTES) }
}

/// A nonnull root is borrowed and must remain open until this call returns.
unsafe fn load_file_at(
    root: Handle,
    name: &mut UnicodeString,
    budget: usize,
) -> Result<FirmwareBuffer, NtStatus> {
    let mut handle: Handle = core::ptr::null_mut();
    let mut iosb = IoStatusBlock::default();
    let mut attributes = ObjectAttributes {
        length: core::mem::size_of::<ObjectAttributes>() as u32,
        root_directory: root,
        object_name: name,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_KERNEL_HANDLE,
        security_descriptor: core::ptr::null_mut(),
        security_quality_of_service: core::ptr::null_mut(),
    };
    let status = unsafe {
        ZwCreateFile(
            &mut handle,
            GENERIC_READ,
            &mut attributes,
            &mut iosb,
            core::ptr::null(),
            FILE_ATTRIBUTE_NORMAL,
            FILE_SHARE_READ,
            FILE_OPEN,
            FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE,
            core::ptr::null_mut(),
            0,
        )
    };
    if status < 0 {
        return Err(NtStatus(status));
    }
    if handle.is_null() {
        return Err(NtStatus::UNSUCCESSFUL);
    }
    let _file = OwnedHandle(handle);
    if iosb.status < 0 {
        return Err(NtStatus(iosb.status));
    }

    let mut info = FileStandardInformation {
        allocation_size: 0,
        end_of_file: 0,
        number_of_links: 0,
        delete_pending: 0,
        directory: 0,
        _pad: [0; 2],
    };
    iosb = IoStatusBlock::default();
    let status = unsafe {
        ZwQueryInformationFile(
            handle,
            &mut iosb,
            (&mut info as *mut FileStandardInformation).cast(),
            core::mem::size_of::<FileStandardInformation>() as u32,
            FILE_STANDARD_INFORMATION_CLASS,
        )
    };
    if status < 0 {
        return Err(NtStatus(status));
    }
    if iosb.status < 0 {
        return Err(NtStatus(iosb.status));
    }
    // All meaningful fields must be present. Tail padding need not be counted.
    let minimum_info = core::mem::offset_of!(FileStandardInformation, directory) + 1;
    if iosb.information < minimum_info
        || iosb.information > core::mem::size_of::<FileStandardInformation>()
    {
        return Err(NtStatus::UNSUCCESSFUL);
    }
    if info.directory != 0 || info.end_of_file <= 0 || info.end_of_file as u64 > budget as u64 {
        return Err(NtStatus::INVALID_PARAMETER);
    }
    let total_len = info.end_of_file as usize;
    let pointer: Pvoid = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, total_len, NVWIN_POOL_TAG) };
    if pointer.is_null() {
        return Err(NtStatus::INSUFFICIENT_RESOURCES);
    }
    let buffer = FirmwareBuffer {
        ptr: pointer.cast(),
        len: total_len,
    };
    let offset: i64 = 0;
    iosb = IoStatusBlock::default();
    let status = unsafe {
        ZwReadFile(
            handle,
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            &mut iosb,
            pointer,
            total_len as u32,
            &offset,
            core::ptr::null(),
        )
    };
    // This synchronous handle makes ZwReadFile wait for completion. A second wait
    // on this file handle would violate its documented contract.
    if status < 0 {
        return Err(NtStatus(status));
    }
    if iosb.status < 0 {
        return Err(NtStatus(iosb.status));
    }
    if iosb.information != total_len {
        return Err(NtStatus::UNSUCCESSFUL);
    }
    Ok(buffer)
}

/// Loads the selected GSP file beside this miniport's installed image. This does
/// not search other DriverStore folders or provision missing signed artifacts.
///
/// # Safety
/// Call in a system thread at PASSIVE_LEVEL with special kernel APCs enabled.
/// Initialization must precede this call, and unload must wait for all callers.
#[inline(never)]
pub unsafe fn load_driver_store_gsp(family: ArchFamily) -> Result<FirmwareBuffer, NtStatus> {
    const fn wide<const N: usize>(ascii: &[u8; N]) -> [u16; N] {
        let mut output = [0; N];
        let mut index = 0;
        while index < N {
            output[index] = ascii[index] as u16;
            index += 1;
        }
        output
    }
    const GA10X: [u16; 14] = wide(b"gsp_ga10x.bin\0");
    const TU10X: [u16; 14] = wide(b"gsp_tu10x.bin\0");
    let pointer = match driver_store_gsp_filename(family) {
        Some("gsp_ga10x.bin") => GA10X.as_ptr(),
        Some("gsp_tu10x.bin") => TU10X.as_ptr(),
        _ => return Err(NtStatus::NOT_SUPPORTED),
    };
    let root = IMAGE_DIRECTORY.load(Ordering::Acquire);
    if root.is_null() {
        return Err(NtStatus::NO_SUCH_DEVICE);
    }
    let mut name = UnicodeString::empty();
    unsafe { RtlInitUnicodeString(&mut name, pointer) };
    unsafe { load_file_at(root, &mut name, MAX_FIRMWARE_BYTES) }
}

/// Counted ASCII leaf name, without NUL. This deliberately accepts a small
/// basename subset, not arbitrary NT paths. No version/role filename is guessed.
#[derive(Clone, Copy, Debug)]
pub struct FirmwareName<'a> {
    units: &'a [u16],
}
impl<'a> FirmwareName<'a> {
    pub fn new(units: &'a [u16]) -> Result<Self, NtStatus> {
        let alnum = |unit: u16| unit <= 127 && (unit as u8).is_ascii_alphanumeric();
        if units.is_empty()
            || units.len() > 128
            || !alnum(units[0])
            || !alnum(units[units.len() - 1])
            || units
                .iter()
                .any(|unit| !alnum(*unit) && !matches!(*unit, 0x2d | 0x2e | 0x5f))
        {
            return Err(NtStatus::INVALID_PARAMETER);
        }
        Ok(Self { units })
    }
    fn same_name(self, other: Self) -> bool {
        self.units.len() == other.units.len()
            && self
                .units
                .iter()
                .zip(other.units)
                .all(|(a, b)| (*a as u8).eq_ignore_ascii_case(&(*b as u8)))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct AdaFirmwareNames<'a> {
    pub gsp: FirmwareName<'a>,
    pub booter_load: FirmwareName<'a>,
    pub booter_unload: FirmwareName<'a>,
    pub riscv_bootloader: FirmwareName<'a>,
    pub scrubber: FirmwareName<'a>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArtifactLoadFailure {
    pub role: ArtifactRole,
    pub status: NtStatus,
}

/// CPU-owned file bytes, not GPU DMA resources. Any partial acquisition drops
/// its prefix. Borrowed plans cannot outlive this owner. No boot runs on Drop.
pub struct AdaFirmwareBuffers {
    gsp: FirmwareBuffer,
    booter_load: FirmwareBuffer,
    booter_unload: FirmwareBuffer,
    riscv_bootloader: FirmwareBuffer,
    scrubber: FirmwareBuffer,
}
/// Policy must ultimately come from an independently authenticated release.
/// Matching caller-supplied pins alone does not establish trust.
#[derive(Clone, Copy)]
pub struct AdaReleasePins<'a> {
    pub release: &'a str,
    pub gsp: [u8; 32],
    pub booter_load: [u8; 32],
    pub booter_unload: [u8; 32],
    pub riscv_bootloader: [u8; 32],
    pub scrubber: [u8; 32],
}

#[derive(Debug, PartialEq, Eq)]
pub enum PinError {
    MissingCallback,
    RomAllocation,
    RomRead(NtStatus),
    RomLength(u32),
    RomHash(NtStatus),
    RomMismatch,
    Fwsec(LayoutError),
    Artifacts(ArtifactParseError),
    ConfigRead(NtStatus),
    ConfigLength(u32),
    UnsupportedBoard,
    UnapprovedBoard,
    InvalidPolicy,
    Hash(ArtifactRole, NtStatus),
    Mismatch(ArtifactRole),
}

#[cfg(target_os = "windows")]
#[cfg_attr(test, link(name = "bcrypt"))]
#[cfg_attr(not(test), link(name = "cng"))]
unsafe extern "system" {
    fn BCryptHash(
        algorithm: Handle,
        secret: *const u8,
        secret_len: u32,
        input: *const u8,
        len: u32,
        output: *mut u8,
        output_len: u32,
    ) -> i32;
}

/// # Safety
/// Windows kernel callers must execute at PASSIVE_LEVEL.
pub(super) unsafe fn file_sha256(input: &[u8]) -> Result<[u8; 32], NtStatus> {
    let mut digest = [0; 32];
    #[cfg(target_os = "windows")]
    {
        let len = u32::try_from(input.len()).map_err(|_| NtStatus::INVALID_PARAMETER)?;
        // bcrypt.h (26100), BCRYPT_SHA256_ALG_HANDLE. No secret for SHA-256.
        // BCryptHash borrows the entire immutable input for this synchronous call.
        let status = unsafe {
            BCryptHash(
                0x41usize as Handle,
                core::ptr::null(),
                0,
                input.as_ptr(),
                len,
                digest.as_mut_ptr(),
                32,
            )
        };
        if status != 0 {
            return Err(NtStatus(status));
        }
    }
    #[cfg(all(test, target_os = "linux"))]
    {
        #[link(name = "crypto")]
        unsafe extern "C" {
            fn SHA256(input: *const u8, len: usize, output: *mut u8) -> *mut u8;
        }
        if unsafe { SHA256(input.as_ptr(), input.len(), digest.as_mut_ptr()) }.is_null() {
            return Err(NtStatus::UNSUCCESSFUL);
        }
    }
    #[cfg(not(any(target_os = "windows", all(test, target_os = "linux"))))]
    compile_error!("No firmware digest provider for this target");
    Ok(digest)
}

pub struct PinnedFirmware<'a> {
    bytes: AdaArtifactBytes<'a>,
    release: &'a str,
}

/// WDK dispmprt.h DXGKCB_READ_DEVICE_SPACE. Read-only configuration and expansion ROM access.
pub type ReadDeviceSpace = unsafe extern "system" fn(Handle, u32, Pvoid, u32, u32, *mut u32) -> i32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LaptopBoard {
    device: u16,
    revision: u8,
    subclass: u8,
    subsystem_vendor: u16,
    subsystem_device: u16,
}

impl LaptopBoard {
    unsafe fn read(handle: Handle, read: Option<ReadDeviceSpace>) -> Result<Self, PinError> {
        let read = read
            .filter(|_| !handle.is_null())
            .ok_or(PinError::MissingCallback)?;
        // PCI_COMMON_HEADER, type 0, including the multifunction variant.
        // An aligned buffer also accommodates implementations using ULONG reads.
        #[repr(align(4))]
        struct Header([u8; 64]);
        let mut header = Header([0; 64]);
        let mut count = 0;
        let length = header.0.len() as u32;
        let status = unsafe {
            read(
                handle,
                0,
                header.0.as_mut_ptr().cast(),
                0,
                length,
                &mut count,
            )
        };
        if status != 0 {
            return Err(PinError::ConfigRead(NtStatus(status)));
        }
        if count != length {
            return Err(PinError::ConfigLength(count));
        }
        let h = &header.0;
        let word = |i: usize| u16::from_le_bytes([h[i], h[i + 1]]);
        let board = Self {
            device: word(2),
            revision: h[8],
            subclass: h[10],
            subsystem_vendor: word(44),
            subsystem_device: word(46),
        };
        if h[14] & 0x7f != 0
            || !matches!(board.device, 0x28a1 | 0x28e1)
            || !nv_win_core::hardware::pci_admitted(h[11], board.subclass, word(0), board.device)
            || matches!(board.subsystem_vendor, 0 | 0xffff)
            || matches!(board.subsystem_device, 0 | 0xffff)
        {
            return Err(PinError::UnsupportedBoard);
        }
        Ok(board)
    }
}

// The public Ada base BIOS maximum is an upper bound, never a read length.
const ADA_BASE_BIOS_MAX: u32 = 1 << 20;
const DXGK_WHICHSPACE_ROM: u32 = 0x5269_6350;

#[derive(Clone, Copy)]
struct RomPin {
    length: u32,
    sha256: [u8; 32],
}

type BoardRecord<'a> = (LaptopBoard, AdaReleasePins<'a>, RomPin);
const APPROVED: &[BoardRecord<'static>] = &[];

/// Keep the single checked ROM snapshot alive for every borrowed FWSEC plan.
pub struct LaptopFirmware<'a> {
    adapter: Handle,
    files: PinnedFirmware<'a>,
    rom: FirmwareBuffer,
    fwsec_register: u32,
}

impl<'a> LaptopFirmware<'a> {
    /// All fuse observations must belong to this live adapter and attempt.
    pub fn boot_plan(
        &self,
        fuses: AdaSignatureFuses,
        cc_mode: bool,
        fwsec_fuse: u32,
    ) -> Result<crate::laptop_boot::LaptopBootPlan<'_>, PinError> {
        let artifacts = self
            .files
            .plan(fuses, cc_mode)
            .map_err(PinError::Artifacts)?;
        crate::laptop_boot::LaptopBootPlan::new(
            artifacts,
            self.adapter,
            self.rom.as_slice(),
            fwsec_fuse,
        )
        .map_err(PinError::Fwsec)
    }

    pub fn files(&self) -> &PinnedFirmware<'a> {
        &self.files
    }

    /// Descriptor-derived address only. No fuse is read here.
    pub fn fwsec_register(&self) -> u32 {
        self.fwsec_register
    }

    /// Use the region from the same adapter's prepared handoff.
    pub fn frts_plan<'b>(
        &'b self,
        fuse: u32,
        region: &'b AdaFrtsRegion,
    ) -> Result<FwsecV3Plan<'b>, LayoutError> {
        region.plan(self.rom.as_slice(), fuse)
    }

    pub fn restore_plan(&self, fuse: u32) -> Result<FwsecV3Plan<'_>, LayoutError> {
        FwsecV3Plan::from_vbios(self.rom.as_slice(), fuse, FwsecCommand::RestoreBootState)
    }
}

impl AdaFirmwareBuffers {
    /// # Safety
    /// Supply the same live adapter's WDDM handle and callback at PASSIVE_LEVEL.
    /// Serialize against stop, removal and power transitions through planning.
    pub unsafe fn match_adapter(
        &self,
        handle: Handle,
        read: Option<ReadDeviceSpace>,
    ) -> Result<LaptopFirmware<'_>, PinError> {
        unsafe { self.match_records(handle, read, APPROVED, |input| file_sha256(input)) }
    }

    unsafe fn match_records<'a>(
        &'a self,
        handle: Handle,
        read: Option<ReadDeviceSpace>,
        records: &[BoardRecord<'a>],
        mut hash: impl FnMut(&[u8]) -> Result<[u8; 32], NtStatus>,
    ) -> Result<LaptopFirmware<'a>, PinError> {
        let callback = read.ok_or(PinError::MissingCallback)?;
        let board = unsafe { LaptopBoard::read(handle, read)? };
        let (files, pin) = self.select(board, records, &mut hash)?;
        let len = pin.length as usize;
        let ptr = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, len, NVWIN_POOL_TAG) };
        if ptr.is_null() {
            return Err(PinError::RomAllocation);
        }
        let rom = FirmwareBuffer {
            ptr: ptr.cast(),
            len,
        };
        let mut count = 0;
        let status =
            unsafe { callback(handle, DXGK_WHICHSPACE_ROM, ptr, 0, pin.length, &mut count) };
        if status != 0 {
            return Err(PinError::RomRead(NtStatus(status)));
        }
        if count != pin.length {
            return Err(PinError::RomLength(count));
        }
        let bytes = rom.as_slice();
        if hash(bytes).map_err(PinError::RomHash)? != pin.sha256 {
            return Err(PinError::RomMismatch);
        }
        let location = find_fwsec_for_arch(bytes, false).map_err(PinError::Fwsec)?;
        let fwsec = parse_fwsec(bytes, &location).map_err(PinError::Fwsec)?;
        if fwsec.ucode.engine_id != 0x400 {
            return Err(PinError::Fwsec(LayoutError::Unsupported));
        }
        let fwsec_register = fwsec.ucode.fuse_register().map_err(PinError::Fwsec)?;
        Ok(LaptopFirmware {
            adapter: handle,
            files,
            rom,
            fwsec_register,
        })
    }

    fn select<'a>(
        &'a self,
        board: LaptopBoard,
        records: &[BoardRecord<'a>],
        hash: impl FnMut(&[u8]) -> Result<[u8; 32], NtStatus>,
    ) -> Result<(PinnedFirmware<'a>, RomPin), PinError> {
        let mut matching = records.iter().filter(|(target, ..)| *target == board);
        let (_, pins, rom) = matching.next().ok_or(PinError::UnapprovedBoard)?;
        if matching.next().is_some()
            || !(512..=ADA_BASE_BIOS_MAX).contains(&rom.length)
            || !rom.length.is_multiple_of(512)
            || rom.sha256 == [0; 32]
        {
            return Err(PinError::InvalidPolicy);
        }
        Ok((self.check_pins(pins, hash)?, *rom))
    }

    #[cfg(test)]
    pub(super) unsafe fn match_release<'a>(
        &'a self,
        pins: &AdaReleasePins<'a>,
    ) -> Result<PinnedFirmware<'a>, PinError> {
        self.check_pins(pins, |input| unsafe { file_sha256(input) })
    }

    fn check_pins<'a>(
        &'a self,
        pins: &AdaReleasePins<'a>,
        mut hash: impl FnMut(&[u8]) -> Result<[u8; 32], NtStatus>,
    ) -> Result<PinnedFirmware<'a>, PinError> {
        use ArtifactRole::*;
        let entries = [
            (Gsp, &self.gsp, &pins.gsp),
            (BooterLoad, &self.booter_load, &pins.booter_load),
            (BooterUnload, &self.booter_unload, &pins.booter_unload),
            (
                RiscvBootloader,
                &self.riscv_bootloader,
                &pins.riscv_bootloader,
            ),
            (Scrubber, &self.scrubber, &pins.scrubber),
        ];
        if pins.release.is_empty() || pins.release.as_bytes().contains(&0) {
            return Err(PinError::InvalidPolicy);
        }
        for (i, (_, _, pin)) in entries.iter().enumerate() {
            if **pin == [0; 32] || entries[..i].iter().any(|(_, _, other)| other == pin) {
                return Err(PinError::InvalidPolicy);
            }
        }
        for (role, file, pin) in entries {
            let actual = hash(file.as_slice()).map_err(|status| PinError::Hash(role, status))?;
            if actual != *pin {
                return Err(PinError::Mismatch(role));
            }
        }
        Ok(PinnedFirmware {
            release: pins.release,
            bytes: AdaArtifactBytes {
                gsp: self.gsp.as_slice(),
                booter_load: self.booter_load.as_slice(),
                booter_unload: self.booter_unload.as_slice(),
                riscv_bootloader: self.riscv_bootloader.as_slice(),
                scrubber: self.scrubber.as_slice(),
            },
        })
    }
}

impl<'a> PinnedFirmware<'a> {
    pub fn signature_registers(&self) -> Result<AdaSignatureRegisters, ArtifactParseError> {
        self.bytes.signature_registers()
    }
    pub fn plan(
        &self,
        fuses: AdaSignatureFuses,
        cc_mode: bool,
    ) -> Result<AdaArtifactPlan<'a>, ArtifactParseError> {
        AdaArtifactPlan::parse(self.bytes, fuses, cc_mode, self.release)
    }
}

/// Loads five caller-selected artifacts beside this driver's installed image.
/// Names must be unique under ASCII case folding. A shared 128 MiB budget is
/// enforced from each queried size before allocation. No signed-artifact
/// provenance, compatibility or hardware authentication is implied.
///
/// # Safety
/// System thread, PASSIVE_LEVEL, special kernel APCs enabled. Directory setup
/// must precede this call; unload must wait for every active file operation.
#[inline(never)]
pub unsafe fn load_ada_firmware(
    names: AdaFirmwareNames<'_>,
) -> Result<AdaFirmwareBuffers, ArtifactLoadFailure> {
    let entries = [
        (ArtifactRole::Gsp, names.gsp),
        (ArtifactRole::BooterLoad, names.booter_load),
        (ArtifactRole::BooterUnload, names.booter_unload),
        (ArtifactRole::RiscvBootloader, names.riscv_bootloader),
        (ArtifactRole::Scrubber, names.scrubber),
    ];
    for (index, (_, name)) in entries.iter().enumerate() {
        for (role, other) in &entries[index + 1..] {
            if name.same_name(*other) {
                return Err(ArtifactLoadFailure {
                    role: *role,
                    status: NtStatus::INVALID_PARAMETER,
                });
            }
        }
    }
    let root = IMAGE_DIRECTORY.load(Ordering::Acquire);
    if root.is_null() {
        return Err(ArtifactLoadFailure {
            role: ArtifactRole::Gsp,
            status: NtStatus::NO_SUCH_DEVICE,
        });
    }
    let mut remaining = MAX_FIRMWARE_BYTES;
    let mut read = |role, leaf: FirmwareName<'_>| -> Result<FirmwareBuffer, ArtifactLoadFailure> {
        let mut name = UnicodeString {
            length: (leaf.units.len() * 2) as u16,
            maximum_length: (leaf.units.len() * 2) as u16,
            buffer: leaf.units.as_ptr().cast_mut(),
        };
        // ZwCreateFile's object name is an input; the pointed-to units remain
        // borrowed and immutable throughout synchronous acquisition.
        let buffer = unsafe { load_file_at(root, &mut name, remaining) }
            .map_err(|status| ArtifactLoadFailure { role, status })?;
        remaining -= buffer.len;
        Ok(buffer)
    };
    let gsp = read(ArtifactRole::Gsp, names.gsp)?;
    let booter_load = read(ArtifactRole::BooterLoad, names.booter_load)?;
    let booter_unload = read(ArtifactRole::BooterUnload, names.booter_unload)?;
    let riscv_bootloader = read(ArtifactRole::RiscvBootloader, names.riscv_bootloader)?;
    let scrubber = read(ArtifactRole::Scrubber, names.scrubber)?;
    Ok(AdaFirmwareBuffers {
        gsp,
        booter_load,
        booter_unload,
        riscv_bootloader,
        scrubber,
    })
}
