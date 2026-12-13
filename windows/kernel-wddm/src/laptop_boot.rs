//! Borrow the five parsed files and the checked ROM for one normal-boot preparation.
use crate::nt::Handle;
use nv_win_core::gpu::ada_artifacts::AdaArtifactPlan;
use nv_win_core::gpu::ada_wpr::AdaFrtsRegion;
use nv_win_core::gpu::fwsec::{find_fwsec_for_arch, parse_fwsec, FwsecV3Plan};
use nv_win_core::gpu::ga10x_gsp::LayoutError;

pub struct LaptopBootPlan<'a> {
    artifacts: AdaArtifactPlan<'a>,
    adapter: Handle,
    rom: &'a [u8],
    fuse: u32,
    image_bytes: usize,
}

impl<'a> LaptopBootPlan<'a> {
    pub(crate) fn new(
        artifacts: AdaArtifactPlan<'a>,
        adapter: Handle,
        rom: &'a [u8],
        fuse: u32,
    ) -> Result<Self, LayoutError> {
        let location = find_fwsec_for_arch(rom, false)?;
        let fw = parse_fwsec(rom, &location)?;
        if adapter.is_null() || fw.ucode.engine_id != 0x400 {
            return Err(LayoutError::Unsupported);
        }
        fw.ucode.fuse_register()?;
        fw.ucode.signature_index(fuse)?;
        Ok(Self {
            artifacts,
            adapter,
            rom,
            fuse,
            image_bytes: fw.ucode.image_len as usize,
        })
    }

    pub(crate) fn artifacts(&self) -> &AdaArtifactPlan<'a> {
        &self.artifacts
    }
    pub(crate) fn adapter(&self) -> Handle {
        self.adapter
    }
    pub(crate) fn image_bytes(&self) -> usize {
        self.image_bytes
    }

    pub(crate) fn frts<'b>(
        &'b self,
        region: &'b AdaFrtsRegion,
    ) -> Result<FwsecV3Plan<'b>, LayoutError> {
        region.plan(self.rom, self.fuse)
    }
}
