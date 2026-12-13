//! Host-only model for public reset trace comparison. No device is opened.
use nv_win_abi::NvStatus;
use nv_win_core::gpu::{falcon_dma::FalconDmaIo, falcon_reset::*};
use std::io::{self, BufRead};
struct Io {
    engine: AdaFalcon,
    pre: u32,
    scrub: u32,
    mode: u32,
    switch: u32,
    word: u32,
    started: bool,
    scrubbed: bool,
    switched: bool,
    tick: u64,
}
impl FalconDmaIo for Io {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        let p = self.engine.primary();
        let s = self.engine.secondary();
        let v = if r == p + ENGINE {
            self.started = true;
            self.word
        } else if r == p + HWCFG2 {
            if !self.started {
                if self.pre > 0 {
                    self.pre -= 1;
                    0
                } else {
                    RESET_READY
                }
            } else if !self.scrubbed {
                if self.scrub > 0 {
                    self.scrub -= 1;
                    MEM_SCRUBBING
                } else {
                    self.scrubbed = true;
                    0
                }
            } else if self.mode == 0 {
                0
            } else {
                RISCV_ENABLED
            }
        } else if r == s + BCR_CTRL {
            if !self.switched {
                if self.mode == 2 {
                    CORE_RISCV
                } else {
                    0
                }
            } else if self.switch > 0 {
                self.switch -= 1;
                0
            } else {
                CORE_VALID
            }
        } else {
            panic!("unexpected register {r:x}")
        };
        print!("R:{r:08x}:{v:08x};");
        Ok(v)
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
        if r == self.engine.primary() + ENGINE {
            self.word = v;
        } else if r == self.engine.secondary() + BCR_CTRL {
            self.switched = true;
        } else {
            assert_eq!(r, self.engine.primary() + RM);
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
        println!("GSP_BASE={}", GSP_BASE);
        println!("SEC2_BASE={}", SEC2_BASE);
        println!("SECONDARY_OFFSET={}", SECONDARY_OFFSET);
        println!("GSP_SECONDARY={}", AdaFalcon::Gsp.secondary());
        println!("SEC2_SECONDARY={}", AdaFalcon::Sec2.secondary());
        println!("HWCFG2={}", HWCFG2);
        println!("ENGINE={}", ENGINE);
        println!("RM={}", RM);
        println!("BCR_CTRL={}", BCR_CTRL);
        println!("RESET_READY={}", RESET_READY);
        println!("MEM_SCRUBBING={}", MEM_SCRUBBING);
        println!("RISCV_ENABLED={}", RISCV_ENABLED);
        println!("CORE_RISCV={}", CORE_RISCV);
        println!("CORE_VALID={}", CORE_VALID);
        println!("RESET_PROPAGATION_READS={}", RESET_PROPAGATION_READS);
        println!("PRE_RESET_TIMEOUT_US={}", PRE_RESET_TIMEOUT_US);
        println!("PRIV_ERROR_MASK={}", PRIV_ERROR_MASK);
        println!("PRIV_ERROR_VALUE={}", PRIV_ERROR_VALUE);
        return;
    }

    for line in io::stdin().lock().lines() {
        let a: Vec<u32> = line
            .unwrap()
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let engine = if a[0] == 0 {
            AdaFalcon::Gsp
        } else {
            AdaFalcon::Sec2
        };
        let mut io = Io {
            engine,
            pre: a[1],
            scrub: a[2],
            mode: a[3],
            switch: a[4],
            word: a[5],
            started: false,
            scrubbed: false,
            switched: false,
            tick: 0,
        };
        let result = reset(&mut io, engine, a[6], ResetBudget::new(100, 64).unwrap());
        println!("END:{}", result.err().map_or(0, |e| e.status.0));
    }
}
