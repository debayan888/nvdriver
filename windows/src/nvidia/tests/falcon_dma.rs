//! No device is opened. Trace I/O and failures are synthetic host events.
use nv_win_abi::NvStatus;
use nv_win_core::gpu::falcon_dma::*;
use nv_win_core::gpu::fwsec::HsUcode;
use std::collections::VecDeque;

fn ucode() -> HsUcode {
    HsUcode {
        image_len: 0x2000,
        imem_base_img: 0x400,
        imem_base: 0x800,
        imem_size: 0x200,
        dmem_base_img: 0x1000,
        dmem_base: 0x200,
        dmem_size: 0x300,
        boot_addr: 0x1800,
        sig_base_img: 0x1000,
        sig_size: 384,
        sig_count: 1,
        ..Default::default()
    }
}
#[derive(Debug, PartialEq)]
enum Event {
    Read(u32, u32),
    Write(u32, u32),
}
#[derive(Default)]
struct Io {
    reads: VecDeque<u32>,
    events: Vec<Event>,
    fail_at: Option<usize>,
}
impl FalconDmaIo for Io {
    fn read32(&mut self, r: u32) -> Result<u32, NvStatus> {
        if self.fail_at == Some(self.events.len()) {
            return Err(NvStatus::INVALID_DATA);
        }
        let v = self.reads.pop_front().expect("unexpected poll");
        self.events.push(Event::Read(r, v));
        Ok(v)
    }
    fn write32(&mut self, r: u32, v: u32) -> Result<(), NvStatus> {
        if self.fail_at == Some(self.events.len()) {
            return Err(NvStatus::INVALID_DATA);
        }
        self.events.push(Event::Write(r, v));
        Ok(())
    }
}
fn ready() -> Io {
    Io {
        reads: VecDeque::from([0, 0, 0, 2]),
        ..Default::default()
    }
}
#[test]
fn virtual_source_tags_are_distinct_from_physical_destination() {
    let p = HsDmaPlan::new(&ucode(), 0x12_3456_0000, 0x2000).unwrap();
    assert_eq!(
        (
            p.imem().source_base(),
            p.imem().source_offset(),
            p.imem().destination(),
            p.imem().bytes(),
            p.imem().command()
        ),
        (0x12_3455_ec00, 0x1800, 0x800, 0x200, 0x614)
    );
    assert_eq!(
        (
            p.dmem().source_base(),
            p.dmem().source_offset(),
            p.dmem().destination(),
            p.dmem().bytes(),
            p.dmem().command()
        ),
        (0x12_3456_1000, 0, 0x200, 0x300, 0x600)
    );
}
#[test]
fn queue_space_precedes_base_and_each_command_with_idle_at_end() {
    let p = HsDmaPlan::new(&ucode(), 0x12_3456_0000, 0x2000).unwrap();
    let mut io = ready();
    p.imem().execute(&mut io, 0x87000, 4).unwrap();
    assert_eq!(
        io.events,
        vec![
            Event::Read(0x87118, 0),
            Event::Write(0x87110, 0x123455ec),
            Event::Write(0x87128, 0),
            Event::Read(0x87118, 0),
            Event::Write(0x87114, 0x800),
            Event::Write(0x8711c, 0x1800),
            Event::Write(0x87118, 0x614),
            Event::Read(0x87118, 0),
            Event::Write(0x87114, 0x900),
            Event::Write(0x8711c, 0x1900),
            Event::Write(0x87118, 0x614),
            Event::Read(0x87118, 2)
        ]
    );
    assert!(io.reads.is_empty());
}
#[test]
fn blocked_queue_does_not_change_base_and_later_timeouts_stop_commands() {
    let p = HsDmaPlan::new(&ucode(), 0x1234_0000, 0x2000).unwrap();
    for values in [vec![1, 1, 1], vec![0, 1, 1, 1], vec![0, 0, 0, 0, 0, 0]] {
        let mut io = Io {
            reads: values.into(),
            ..Default::default()
        };
        assert_eq!(p.imem().execute(&mut io, 0, 3), Err(NvStatus::TIMEOUT));
        let writes = io
            .events
            .iter()
            .filter(|e| matches!(e, Event::Write(_, _)))
            .count();
        assert_eq!(
            writes,
            match io.events.len() {
                3 => 0,
                6 => 2,
                _ => 8,
            }
        );
    }
}
#[test]
fn every_io_failure_stops_without_followup_access() {
    let p = HsDmaPlan::new(&ucode(), 0x1234_0000, 0x2000).unwrap();
    for at in 0..12 {
        let mut io = ready();
        io.fail_at = Some(at);
        assert_eq!(p.imem().execute(&mut io, 0, 4), Err(NvStatus::INVALID_DATA));
        assert_eq!(io.events.len(), at);
    }
}
#[test]
fn invalid_images_addresses_alignments_and_extents_are_rejected() {
    assert!(HsDmaPlan::new(&ucode(), 0x1000, 0x2000).is_err()); // signed base underflow
    assert!(HsDmaPlan::new(&ucode(), 0x4001, 0x2000).is_err());
    assert!(HsDmaPlan::new(&ucode(), 1 << 49, 0x2000).is_err());
    assert!(HsDmaPlan::new(&ucode(), (1 << 49) - 256, 0x2000).is_err());
    assert!(HsDmaPlan::new(&ucode(), 0x4000, 0x1fff).is_err());
    for field in 0..8 {
        let mut u = ucode();
        match field {
            0 => u.imem_base = 0xff_ff00,
            1 => u.imem_base = 1,
            2 => u.boot_addr = 1,
            3 => u.boot_addr = 0xffff_ff00,
            4 => u.dmem_base = 0xff_ff00,
            5 => u.imem_size = 0,
            6 => u.imem_base_img = 1,
            7 => u.dmem_base_img = 1,
            _ => unreachable!(),
        }
        assert!(HsDmaPlan::new(&u, 0x4000, 0x2000).is_err(), "case {field}");
    }
}
#[test]
fn invalid_poll_budget_and_aperture_fail_before_io() {
    let p = HsDmaPlan::new(&ucode(), 0x4000, 0x2000).unwrap();
    let mut io = Io::default();
    for (base, budget) in [(0, 0), (1, 4), (0xffff_fffc, 4)] {
        assert_eq!(
            p.imem().execute(&mut io, base, budget),
            Err(NvStatus::INVALID_ARGUMENT)
        );
    }
    assert!(io.events.is_empty());
}
#[test]
fn last_legal_destination_block_and_high_address_bits_do_not_wrap() {
    let mut u = ucode();
    u.imem_base = 0xff_fe00;
    let p = HsDmaPlan::new(&u, (1 << 48) + 0x12340000, 0x2000).unwrap();
    let mut io = ready();
    p.imem().execute(&mut io, 0, 4).unwrap();
    assert!(io.events.contains(&Event::Write(DMA_BASE_HIGH, 0x100)));
    assert!(io
        .events
        .contains(&Event::Write(DMA_MEMORY_OFFSET, 0xff_ff00)));
    u.boot_addr = 0xffff_fe00;
    let p = HsDmaPlan::new(&u, (1 << 48) + 0x12340000, 0x2000).unwrap();
    let mut io = ready();
    p.imem().execute(&mut io, 0, 4).unwrap();
    assert!(io
        .events
        .contains(&Event::Write(DMA_SOURCE_OFFSET, 0xffff_ff00)));
}
