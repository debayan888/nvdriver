//! Host-only trace producer for check_falcon_dma.py; generated records, no GPU.
use nv_win_abi::NvStatus;
use nv_win_core::gpu::{falcon_dma::*, fwsec::HsUcode};
use std::{
    collections::VecDeque,
    io::{self, BufRead},
};
struct Io {
    reads: VecDeque<u32>,
}
impl FalconDmaIo for Io {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        let v = self.reads.pop_front().unwrap();
        print!("R:{r:08x}:{v:08x};");
        Ok(v)
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
        print!("W:{r:08x}:{v:08x};");
        Ok(())
    }
}
fn main() {
    for line in io::stdin().lock().lines() {
        let v: Vec<u64> = line
            .unwrap()
            .split_whitespace()
            .map(|v| v.parse().unwrap())
            .collect();
        let (image, code, va, pa, data, dp, cs, ds, which, q, idle) = (
            v[0],
            v[1] as u32,
            v[2] as u32,
            v[3] as u32,
            v[4] as u32,
            v[5] as u32,
            v[6] as u32,
            v[7] as u32,
            v[8],
            v[9],
            v[10],
        );
        let len = (code + cs).max(data + ds);
        let u = HsUcode {
            image_len: len,
            imem_base_img: code,
            imem_base: pa,
            imem_size: cs,
            dmem_base_img: data,
            dmem_base: dp,
            dmem_size: ds,
            boot_addr: va,
            sig_base_img: data,
            sig_size: 16,
            sig_count: 1,
            ..Default::default()
        };
        let p = HsDmaPlan::new(&u, image, len as usize).unwrap();
        let t = if which == 0 { p.imem() } else { p.dmem() };
        let mut reads = VecDeque::new();
        for _ in 0..=t.bytes() / 256 {
            for _ in 0..q {
                reads.push_back(1);
            }
            reads.push_back(0);
        }
        for _ in 0..idle {
            reads.push_back(0);
        }
        reads.push_back(2);
        let result = t.execute(&mut Io { reads }, 0, 4);
        println!("END:{}", result.err().map_or(0, |e| e.0));
    }
}
