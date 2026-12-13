// SPDX-License-Identifier: MIT
//! Ada release defaults from NVIDIA 620.85.02 bare-metal log registration and
//! kgspSetupLibosInitArgs_IMPL. Layout only. No mappings, fences or execution.
use super::ga10x_gsp::LayoutError;
use super::gsp_boot::{
    GspRadix3Layout, LibosMemoryRegionInitArgument as Entry, LibosMemoryRegionKind as Kind,
    LibosMemoryRegionLoc as Location, PageRun,
};

pub const PAGE: usize = 4096;
pub const OOM_BYTES: usize = 16384;
pub const LOG_COUNT: usize = 8;

#[derive(Clone, Copy, Debug)]
pub struct Log {
    pub tag: [u8; 8],
    pub bytes: usize,
    pub radix: bool,
}

// Registration order, not the LOGIDX enum order. No registry overrides.
pub const LOGS: [Log; LOG_COUNT] = [
    Log {
        tag: *b"LOGINIT\0",
        bytes: 0x10000,
        radix: true,
    },
    Log {
        tag: *b"LOGINTR\0",
        bytes: 0x10000,
        radix: true,
    },
    Log {
        tag: *b"LOGRM\0\0\0",
        bytes: 0x80000,
        radix: true,
    },
    Log {
        tag: *b"LOGMNOC\0",
        bytes: 0x10000,
        radix: true,
    },
    Log {
        tag: *b"LOGDBG\0\0",
        bytes: 0x10000,
        radix: false,
    },
    Log {
        tag: *b"LOGROOT\0",
        bytes: 0x1000,
        radix: false,
    },
    Log {
        tag: *b"LOGRMON\0",
        bytes: 0x1000,
        radix: true,
    },
    Log {
        tag: *b"LOGKRNL\0",
        bytes: 0x10000,
        radix: false,
    },
];

impl Log {
    // This allocator profile places each radix tree immediately before its
    // data within one run. All release logs fit in a single leaf page.
    pub const fn allocation_bytes(&self) -> usize {
        self.bytes + if self.radix { 3 * PAGE } else { 0 }
    }
}

#[derive(Debug)]
pub struct AdaLibos {
    table: PageRun,
    logs: [PageRun; LOG_COUNT],
    rm: PageRun,
    oom: Option<PageRun>,
}

impl AdaLibos {
    /// Caller must separately check against all other live device allocations.
    /// The optional OOM allocation needs an uncached mapping. RMARGS points
    /// to the separately populated GSP arguments page, never the WPR metadata.
    pub fn new(
        table: PageRun,
        logs: [PageRun; LOG_COUNT],
        rm: PageRun,
        oom: Option<PageRun>,
    ) -> Result<Self, LayoutError> {
        let runs = [table, rm, oom.unwrap_or(PageRun::new(0, 0))];
        let mut prior = [(0u64, 0u64); LOG_COUNT + 3];
        for (i, run) in runs.iter().chain(&logs).enumerate() {
            let required = match i {
                0 | 1 => PAGE,
                2 if oom.is_none() => continue,
                2 => OOM_BYTES,
                _ => LOGS[i - 3].allocation_bytes(),
            };
            let end = run
                .dma
                .checked_add(run.bytes)
                .ok_or(LayoutError::BadLayout)?;
            if run.dma == 0
                || run.dma % PAGE as u64 != 0
                || run.bytes != required as u64
                || prior[..i].iter().any(|&(lo, hi)| run.dma < hi && lo < end)
            {
                return Err(LayoutError::BadLayout);
            }
            prior[i] = (run.dma, end);
        }
        Ok(Self {
            table,
            logs,
            rm,
            oom,
        })
    }

    pub(crate) fn allocations(&self) -> impl Iterator<Item = &PageRun> {
        [&self.table, &self.rm]
            .into_iter()
            .chain(&self.logs)
            .chain(&self.oom)
    }

    pub const fn table_address(&self) -> u64 {
        self.table.dma
    }

    /// Initialize only the specified log allocation. Keep data pages zeroed
    /// even when logging is disabled. Invalid sizes fail before any writes.
    pub fn prepare_log(&self, index: usize, out: &mut [u8]) -> Result<(), LayoutError> {
        let log = LOGS.get(index).ok_or(LayoutError::BadLayout)?;
        let run = self.logs[index];
        if out.len() != log.allocation_bytes() {
            return Err(LayoutError::BadLayout);
        }
        let start = out.len() - log.bytes;
        let (tree, data) = out.split_at_mut(start);
        if log.radix {
            let layout =
                GspRadix3Layout::compute(log.bytes as u64).ok_or(LayoutError::BadLayout)?;
            layout
                .build_page_tables(
                    tree,
                    run.dma,
                    &[PageRun::new(run.dma + start as u64, log.bytes as u64)],
                )
                .ok_or(LayoutError::BadLayout)?;
        }
        data.fill(0);
        Ok(())
    }

    /// Write all 4096 bytes, including unused entries and ABI padding.
    /// Table serialization alone supplies no validity proof for its targets.
    pub fn write_table(&self, logging: bool, out: &mut [u8]) -> Result<(), LayoutError> {
        if out.len() != PAGE {
            return Err(LayoutError::BadLayout);
        }
        out.fill(0);
        let mut rows = out.as_chunks_mut::<32>().0.iter_mut();
        let mut push = |e: Entry| -> Result<(), LayoutError> {
            let row = rows.next().ok_or(LayoutError::BadLayout)?;
            row[..8].copy_from_slice(&e.id8.to_le_bytes());
            row[8..16].copy_from_slice(&e.pa.to_le_bytes());
            row[16..24].copy_from_slice(&e.size.to_le_bytes());
            row[24] = e.kind;
            row[25] = e.loc;
            Ok(())
        };
        for (log, run) in LOGS.iter().zip(&self.logs) {
            push(Entry::new(
                log.tag,
                run.dma,
                if logging { log.bytes as u64 } else { 0 },
                if log.radix {
                    Kind::Radix3
                } else {
                    Kind::Contiguous
                },
                Location::Sysmem,
            ))?;
        }
        push(Entry::new(
            *b"RMARGS\0\0",
            self.rm.dma,
            self.rm.bytes,
            Kind::Contiguous,
            Location::Sysmem,
        ))?;
        if let Some(oom) = self.oom {
            push(Entry::new(
                *b"OOMRPT\0\0",
                oom.dma,
                oom.bytes,
                Kind::Contiguous,
                Location::Sysmem,
            ))?;
        }
        Ok(())
    }
}
