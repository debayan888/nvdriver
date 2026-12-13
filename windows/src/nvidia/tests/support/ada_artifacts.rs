//! Generated records, not vendor firmware or executable GPU instructions.
#[path = "boot_artifacts.rs"]
mod boot;
#[path = "gsp_elf.rs"]
mod elf;
use nv_win_core::gpu::ada_artifacts::{AdaArtifactBytes, AdaSignatureFuses};

pub struct Bundle {
    pub gsp: Vec<u8>,
    pub booter_load: Vec<u8>,
    pub booter_unload: Vec<u8>,
    pub riscv_bootloader: Vec<u8>,
    pub scrubber: Vec<u8>,
}
impl Bundle {
    pub fn new() -> Self {
        let mut scrubber = boot::booter(2, 384, 0x81);
        let meta = u32::from_le_bytes(scrubber[40..44].try_into().unwrap()) as usize;
        scrubber[meta + 8..meta + 12].copy_from_slice(&13u32.to_le_bytes());
        Self {
            gsp: elf::build(
                &[0x51; 4097],
                &[0x62; 257],
                b"620.85.02\0",
                ".fwsignature_ad10x",
            ),
            booter_load: boot::booter(2, 384, 0x31),
            booter_unload: boot::booter(2, 384, 0x41),
            riscv_bootloader: boot::wrapper(&boot::descriptor(5, 0), &[0x73; 1103]),
            scrubber,
        }
    }
    pub fn bytes(&self) -> AdaArtifactBytes<'_> {
        AdaArtifactBytes {
            gsp: &self.gsp,
            booter_load: &self.booter_load,
            booter_unload: &self.booter_unload,
            riscv_bootloader: &self.riscv_bootloader,
            scrubber: &self.scrubber,
        }
    }
}
pub fn fuses() -> AdaSignatureFuses {
    AdaSignatureFuses {
        booter_load: 0,
        booter_unload: 1,
        scrubber: 0,
    }
}
