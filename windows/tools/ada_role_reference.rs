// Appended to the host-only test fixture by check_ada_roles.py.
fn main() {
    use std::io::BufRead;
    for value in [
        SCRUBBER_SCRATCH,
        SCRUBBER_SHIFT,
        SCRUBBER_MASK,
        SCRUBBER_DONE,
        WPR2_ADDR_HI,
        WPR2_VALUE_MASK,
        ROLE_FAILED.0,
        INVALID_STATE.0,
        GPU_IN_FULLCHIP_RESET.0,
        NvStatus::TIMEOUT.0,
    ] {
        print!("{value} ");
    }
    println!();
    let image = plan(AdaFalcon::Sec2);
    for line in std::io::stdin().lock().lines() {
        let row: Vec<u64> = line
            .unwrap()
            .split_whitespace()
            .map(|x| x.parse().unwrap())
            .collect();
        let [role, before, after, present, gc6, full, address, fail, result]: [u64; 9] =
            row.try_into().unwrap();
        let mut reads = script(role as usize);
        if role != 1 {
            reads.first_mut().unwrap().1 = before as u32;
            reads.last_mut().unwrap().1 = after as u32;
        }
        let mut io = Io::new(&reads);
        io.after = mail(result as u32, 0x456);
        io.failure = match fail {
            1 => Some(usize::from(role != 1)),
            2 => Some([2, 3, 4][role as usize]),
            _ => None,
        };
        let p = (present != 0).then_some(&image);
        let outcome = match role {
            0 => scrubber_if_needed(&mut io, p),
            1 => booter_load(&mut io, p, address),
            _ => booter_unload_if_needed(
                &mut io,
                p,
                address,
                UnloadState {
                    entering_gc6: gc6 != 0,
                    full_chip_reset: full != 0,
                },
            ),
        };
        for op in io.calls {
            match op {
                Op::Read(r) => print!("R{r:x} "),
                Op::Reset => print!("Z "),
                Op::Execute(m) => match (m.first, m.second) {
                    (None, None) => print!("S "),
                    (Some(a), Some(b)) => print!("B{a:x}/{b:x} "),
                    _ => panic!("partial mailbox pair"),
                },
            }
        }
        println!("={}", outcome.err().map_or(0, |e| e.status.0));
    }
}
