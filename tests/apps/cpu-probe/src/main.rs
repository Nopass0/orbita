//! Test-only ring-3 workloads. The CPU-only mode makes no measured syscalls.
//! Each running copy has its own stack, heap and floating-point accumulator.
use std::{hint::black_box, process::ExitCode};

fn read_loop<R: std::io::Read + std::io::Seek>(mut file: R, duration: std::time::Duration) -> std::io::Result<()> {
    let mut block = vec![0; 64 * 1024];
    let start = std::time::Instant::now();
    file.read_exact(&mut block)?;
    let reference = block.clone();
    loop {
        file.rewind()?;
        file.read_exact(&mut block)?;
        if block != reference {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        if start.elapsed() >= duration { return Ok(()); }
    }
}

fn compute(seed: u64, count: u64) -> bool {
    let delta = seed as f64 + 0.25;
    let mut sum = 0.0;
    let mut value = seed;
    let mut data = vec![seed; 32];
    for i in 0..count {
        let j = (i as usize) & 31;
        sum += black_box(delta);
        value = value.wrapping_add(black_box(seed));
        data[j] = data[j].wrapping_add(seed);
    }
    sum == delta * count as f64
        && value == seed.wrapping_mul(count + 1)
        && data.iter().all(|v| *v == seed.wrapping_mul(count / 32 + 1))
}

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    let seed = match arg.as_deref() {
        Some("io") => {
            let result = std::fs::File::open("/home/user/Alpine.png")
                .and_then(|f| read_loop(f, std::time::Duration::from_secs(75)));
            return if result.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE };
        }
        Some("1") => 17,
        Some("2") => 43,
        Some("fault") => {
            // SAFETY: intentional invalid instruction in an isolated test
            // process. The guest must terminate just this process.
            unsafe { core::arch::asm!("ud2", options(noreturn)) }
        }
        _ => return ExitCode::from(2),
    };
    if compute(seed, 48_000_000) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn repeated_reads_require_a_full_block() {
        for (length, ok) in [(65536, true), (65535, false)] {
            let file = std::io::Cursor::new(vec![42; length]);
            assert_eq!(super::read_loop(file, std::time::Duration::ZERO).is_ok(), ok);
        }
    }

    #[test]
    fn both_register_and_heap_sequences_match() {
        for seed in [17, 43] {
            assert!(super::compute(seed, 32 * 100));
        }
    }
}
