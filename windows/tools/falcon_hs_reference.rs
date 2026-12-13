//! Host-only HS trace producer: generated metadata and scripted I/O, no firmware.
use nv_win_abi::NvStatus;
use nv_win_core::gpu::{
    falcon_dma::FalconDmaIo,
    falcon_hs::*,
    falcon_reset::{AdaFalcon, FalconResetIo},
    fwsec::HsUcode,
};
use std::io::{self, BufRead};
struct Io {
    engine: AdaFalcon,
    alias: bool,
    q: u32,
    idle: u32,
    halt: u32,
    phase_reads: u32,
    sent: u32,
    transfer: usize,
    blocks: [u32; 2],
    started: bool,
    tick: u64,
    m0: u32,
    m1: u32,
}
impl FalconDmaIo for Io {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        let b = self.engine.primary();
        let v = if r == b + FBIF_OFFSET + FBIF_CTL {
            0x100
        } else if r == b + FBIF_OFFSET {
            0x10003
        } else if r == b + 0x118 {
            let idle = self.sent == self.blocks[self.transfer];
            let delay = if idle { self.idle } else { self.q };
            if self.phase_reads < delay {
                self.phase_reads += 1;
                if idle {
                    0
                } else {
                    1
                }
            } else {
                self.phase_reads = 0;
                if idle {
                    self.transfer += 1;
                    self.sent = 0;
                    2
                } else {
                    0
                }
            }
        } else if r == b + CPUCTL {
            let alias = if self.alias { CPU_ALIAS_ENABLED } else { 0 };
            if !self.started {
                alias
            } else if self.halt > 0 {
                self.halt -= 1;
                alias
            } else {
                alias | CPU_HALTED
            }
        } else if r == b + MAILBOX0 {
            self.m0 ^ 0xa55a0000
        } else if r == b + MAILBOX1 {
            self.m1 ^ 0x5aa50000
        } else {
            panic!("unexpected register {r:x}")
        };
        print!("R:{r:08x}:{v:08x};");
        Ok(v)
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
        let b = self.engine.primary();
        if r == b + 0x118 {
            self.sent += 1;
        } else if r == b + CPUCTL || r == b + CPUCTL_ALIAS {
            self.started = true;
        } else if r == b + MAILBOX0 {
            self.m0 = v;
        } else if r == b + MAILBOX1 {
            self.m1 = v;
        }
        print!("W:{r:08x}:{v:08x};");
        Ok(())
    }
}
impl FalconResetIo for Io {
    fn now_us(&mut self) -> Result<u64, NvStatus> {
        let t = self.tick;
        self.tick += 50;
        Ok(t)
    }
    fn poll_step(&mut self) -> Result<(), NvStatus> {
        Ok(())
    }
}
fn main() {
    if std::env::args().nth(1).as_deref() == Some("--facts") {
        for (name, value) in [
            ("FBIF_OFFSET", FBIF_OFFSET),
            ("FBIF_CTL", FBIF_CTL),
            ("ALLOW_PHYSICAL_NO_CONTEXT", ALLOW_PHYSICAL_NO_CONTEXT),
            ("TRANSCFG_MASK", TRANSCFG_MASK),
            ("TRANSCFG_COHERENT_PHYSICAL", TRANSCFG_COHERENT_PHYSICAL),
            ("DMACTL", DMACTL),
            ("BOOTVEC", BOOTVEC),
            ("MAILBOX0", MAILBOX0),
            ("MAILBOX1", MAILBOX1),
            ("CPUCTL", CPUCTL),
            ("CPUCTL_ALIAS", CPUCTL_ALIAS),
            ("CPU_ALIAS_ENABLED", CPU_ALIAS_ENABLED),
            ("CPU_START", CPU_START),
            ("CPU_HALTED", CPU_HALTED),
            ("BROM_SIGNATURE", BROM_SIGNATURE),
            ("BROM_ENGINE_MASK", BROM_ENGINE_MASK),
            ("BROM_UCODE_ID", BROM_UCODE_ID),
            ("BROM_UCODE_MASK", BROM_UCODE_MASK),
            ("BROM_ALGORITHM", BROM_ALGORITHM),
            ("BROM_RSA3K", BROM_RSA3K),
            ("NV_TIMEOUT", NvStatus::TIMEOUT.0),
        ] {
            println!("{name}={value}");
        }
        return;
    }
    for line in io::stdin().lock().lines() {
        let v: Vec<u64> = line
            .unwrap()
            .split_whitespace()
            .map(|s| s.parse().unwrap())
            .collect();
        let engine = if v[0] == 0 {
            AdaFalcon::Gsp
        } else {
            AdaFalcon::Sec2
        };
        let flags = v[2] as u32;
        let u = HsUcode {
            image_len: v[16] as u32,
            imem_base_img: v[7] as u32,
            boot_addr: v[8] as u32,
            imem_base: v[9] as u32,
            imem_size: v[10] as u32,
            dmem_base_img: v[11] as u32,
            dmem_base: v[12] as u32,
            dmem_size: v[13] as u32,
            dmem_sign: 128,
            engine_id: if v[0] == 0 { 0x400 } else { 1 },
            ucode_id: v[14] as u32,
            sig_base_img: v[11] as u32 + 128,
            sig_size: 384,
            sig_count: 1,
            ..Default::default()
        };
        let p = HsLaunchPlan::new(engine, &u, v[6], u.image_len as usize).unwrap();
        let mut io = Io {
            engine,
            alias: v[1] != 0,
            q: v[3] as u32,
            idle: v[4] as u32,
            halt: v[5] as u32,
            phase_reads: 0,
            sent: 0,
            transfer: 0,
            blocks: [u.imem_size / 256, u.dmem_size / 256],
            started: false,
            tick: 0,
            m0: 0,
            m1: 0,
        };
        let mail = MailboxInputs {
            first: (flags & 1 != 0).then_some(v[15] as u32),
            second: (flags & 2 != 0).then_some(!(v[15] as u32)),
        };
        let result = p
            .stage(&mut io, mail, HsLimits::new(2, 100, 64).unwrap())
            .and_then(|staged| staged.start_and_wait());
        println!("END:{}", result.err().map_or(0, |e| e.status.0));
    }
}
