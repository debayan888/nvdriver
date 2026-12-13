// SPDX-License-Identifier: MIT
//! NVIDIA 620.85.02 physical normal boot with default queue sizes.
//! Prepare shared backing and initial RMARGS only. No queue link, messages,
//! encryption, recovery-margin updates, cache publication or hardware access.
use super::{
    ada_libos::{AdaLibos, PAGE},
    ga10x_gsp::LayoutError,
    gsp_boot::PageRun,
};

pub const COMMAND_BYTES: usize = 0x40000;
pub const STATUS_BYTES: usize = 0x80000;
pub const COMMAND_OFFSET: usize = PAGE;
pub const STATUS_OFFSET: usize = COMMAND_OFFSET + COMMAND_BYTES;
pub const SHARED_BYTES: usize = STATUS_OFFSET + STATUS_BYTES;
pub const PAGE_COUNT: usize = SHARED_BYTES / PAGE;
pub const ARGUMENT_BYTES: u16 = 200;
const _: () = assert!(PAGE_COUNT * 8 <= PAGE);

#[derive(Clone, Copy, Debug)]
pub enum StackPlacement {
    Default,
    Libos,
    Dmem,
}

/// Scalar observations for the initial descriptor, before recovery updates.
/// Encryption describes the header ABI only. A secure transport is still required.
#[derive(Clone, Copy, Debug)]
pub struct NormalArgs {
    pub gpu_instance: u32,
    pub paging_config: u32,
    pub stack: StackPlacement,
    pub confidential_compute: bool,
    pub secure_ai: bool,
}

/// Immutable borrow keeps the validated run list and LibOS plan together.
/// The eventual WDDM owner must retain all mappings separately.
#[derive(Debug)]
pub struct QueuePlan<'a> {
    _libos: &'a AdaLibos,
    runs: &'a [PageRun],
}

impl<'a> QueuePlan<'a> {
    /// Logical order starts with the page table itself. Bound the pairwise
    /// alias checks to 193 runs and reject surplus or partial mappings.
    pub fn new(libos: &'a AdaLibos, runs: &'a [PageRun]) -> Result<Self, LayoutError> {
        if runs.is_empty() || runs.len() > PAGE_COUNT {
            return Err(LayoutError::BadLayout);
        }
        let mut remaining = SHARED_BYTES as u64;
        for (i, run) in runs.iter().enumerate() {
            let end = run
                .dma
                .checked_add(run.bytes)
                .ok_or(LayoutError::BadLayout)?;
            if run.dma == 0
                || run.bytes == 0
                || (run.dma | run.bytes) & 0xfff != 0
                || runs[..i]
                    .iter()
                    .chain(libos.allocations())
                    .any(|other| run.dma < other.dma + other.bytes && other.dma < end)
            {
                return Err(LayoutError::BadLayout);
            }
            remaining = remaining
                .checked_sub(run.bytes)
                .ok_or(LayoutError::BadLayout)?;
        }
        if remaining != 0 {
            return Err(LayoutError::BadLayout);
        }
        Ok(Self {
            _libos: libos,
            runs,
        })
    }

    /// Must precede queue initialization. Clears both queues, so never use
    /// on active backing. The page argument is the RMARGS target, not LibOS.
    pub fn prepare(
        &self,
        shared: &mut [u8],
        page: &mut [u8],
        args: NormalArgs,
    ) -> Result<(), LayoutError> {
        if shared.len() != SHARED_BYTES || page.len() != PAGE {
            return Err(LayoutError::BadLayout);
        }
        shared.fill(0);
        let mut pos = 0;
        for run in self.runs {
            for offset in (0..run.bytes).step_by(PAGE) {
                shared[pos..pos + 8].copy_from_slice(&(run.dma + offset).to_le_bytes());
                pos += 8;
            }
        }
        // msgqTxCreate v2.0, CPU side only. The peer owns the status header.
        // Never reconstruct the fragmented PTE array from a base address.
        let tx = &mut shared[COMMAND_OFFSET..COMMAND_OFFSET + 32];
        tx[..2].copy_from_slice(&2u16.to_le_bytes());
        tx[4..8].copy_from_slice(&(COMMAND_BYTES as u32).to_le_bytes());
        tx[8..12].copy_from_slice(&(PAGE as u32).to_le_bytes());
        tx[12..16].copy_from_slice(&(((COMMAND_BYTES - PAGE) / PAGE) as u32).to_le_bytes());
        tx[16..20].copy_from_slice(&(PAGE as u32).to_le_bytes());
        let encrypted = args.confidential_compute || args.secure_ai;
        let dmem =
            !matches!(args.stack, StackPlacement::Libos) && args.paging_config & (1 << 5) == 0;
        page.fill(0);
        page[..4].copy_from_slice(b"GSP ");
        page[4..6].copy_from_slice(&ARGUMENT_BYTES.to_le_bytes());
        page[8..16].copy_from_slice(&(u64::from(dmem) << 1).to_le_bytes());
        page[16..24].copy_from_slice(&u64::from(encrypted).to_le_bytes());
        page[24..32].copy_from_slice(&self.runs[0].dma.to_le_bytes());
        page[32..40].copy_from_slice(&(COMMAND_OFFSET as u64).to_le_bytes());
        page[40..48].copy_from_slice(&(STATUS_OFFSET as u64).to_le_bytes());
        // Header/entry alignments are log2 values. Sizes are in bytes.
        let fields = [
            if encrypted { 40u32 } else { 24 },
            PAGE as u32,
            16 * PAGE as u32,
            4,
            12,
            PAGE_COUNT as u32,
        ];
        for (slot, value) in page[48..72].as_chunks_mut::<4>().0.iter_mut().zip(fields) {
            *slot = value.to_le_bytes();
        }
        page[100..104].copy_from_slice(&args.gpu_instance.to_le_bytes());
        Ok(())
    }
}
