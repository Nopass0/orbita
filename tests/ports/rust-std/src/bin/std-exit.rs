//! Exercise the guest allocator, including a recoverable allocation failure.
#[cfg(not(target_os = "orbita"))]
#[path = "../child_contract.rs"]
mod child_contract;

fn main() {
    use std::{
        env,
        io::{self, Read, Write},
    };
    match env::args().nth(1).as_deref() {
        #[cfg(not(target_os = "orbita"))]
        Some("--parent-test") => {
            let program = env::current_exe().unwrap();
            return child_contract::verify(&program, program.parent().unwrap());
        }
        Some("--min-exit") => std::process::exit(i32::MIN),
        Some("--probe") => std::process::exit(37),
        Some("--inspect") => {
            assert_eq!(env::args().skip(2).collect::<Vec<_>>(), ["", "a b", ""]);
            assert_eq!(io::stdin().read(&mut [0]).unwrap(), 0);
            let value = env::var("ORBITA_CHILD_TEST").unwrap_or_else(|_| {
                if env::var("CHECK_CLEAR").is_ok() {
                    "cleared"
                } else {
                    "absent"
                }
                .into()
            });
            print!("{}|{value}", env::current_dir().unwrap().display());
            io::stdout().flush().unwrap();
            return;
        }
        Some("--emit") => {
            io::stdout().write_all(b"out\0\xff").unwrap();
            io::stdout().flush().unwrap();
            io::stderr().write_all(b"err\0\xfe").unwrap();
            return;
        }
        _ => {}
    }
    for _ in 0..32 {
        let mut bytes = vec![0x5a_u8; 16384];
        bytes.extend_from_within(..);
        assert!(bytes.iter().all(|&b| b == 0x5a));
    }
    // Cross the 4 MiB initial heap and touch each dynamically mapped page.
    let mut large = vec![0_u8; 5 << 20];
    for page in large.chunks_mut(4096) {
        page[0] = 0x5a;
    }
    assert!(large.chunks(4096).all(|page| page[0] == 0x5a));
    drop(large);
    #[cfg(target_os = "orbita")]
    {
        // Exceed the 512 GiB arena without exhausting the machine. A failed
        // growth request must leave the freed block available for reuse.
        let mut retry = Vec::<u8>::new();
        assert!(retry.try_reserve_exact(1 << 40).is_err());
        retry.try_reserve_exact(5 << 20).unwrap();
    }
    println!("upstream std: allocation, growth, release and exhaustion passed");
    std::process::exit(37);
}
