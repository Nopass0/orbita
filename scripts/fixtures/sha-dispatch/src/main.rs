//! Probe the exact RustCrypto SHA-256 feature request also used by SHA-1.
//! QEMU's debug port receives only fixed test inputs' digests.
#![no_std]
#![no_main]

use core::{arch::asm, hint::black_box, panic::PanicInfo};
use sha1::Sha1;
use sha2::{Digest, Sha256};

cpufeatures::new!(shani, "sha", "sse2", "ssse3", "sse4.1");
cpufeatures::new!(avx2, "avx2");
cpufeatures::new!(sha_only, "sha");

fn write(data: &[u8]) {
    for &byte in data {
        // SAFETY: this test runs at CPL0 with an isa-debugcon at port e9.
        unsafe { asm!("out dx,al", in("dx") 0xe9u16, in("al") byte, options(nostack, nomem)) };
    }
}

fn exit(status: u8) -> ! {
    // SAFETY: the test VM supplies an isa-debug-exit device at f4.
    unsafe { asm!("out dx,al", in("dx") 0xf4u16, in("al") status, options(nostack, nomem)) };
    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    exit(10)
}

#[unsafe(no_mangle)]
pub extern "efiapi" fn efi_main(_: usize, _: usize) -> usize {
    let (token, detected) = shani::init_get();
    #[allow(unused_unsafe)]
    let maximum = unsafe { core::arch::x86_64::__cpuid(0) }.eax;
    let expected =
        maximum >= 7 && cpufeatures::__detect_target_features!("sha", "sse2", "ssse3", "sse4.1");
    assert_eq!(expected, detected);
    assert_eq!(token.get(), detected);
    assert_eq!(shani::get(), detected);
    assert!(!avx2::get());
    assert!(!sha_only::get());
    // SAFETY: this image runs only on the BSP and returns via debug-exit.
    // No AP or other thread calls the library during this test.
    #[cfg(feature = "admission")]
    for _ in 0..2 {
        unsafe { cpufeatures::orbita::register_sha256_cpu() };
        assert_eq!(token.get(), detected);
        assert_eq!(shani::get(), detected);
        assert!(!avx2::get());
        assert!(!sha_only::get());
    }
    write(if detected {
        b"hardware\n"
    } else {
        b"portable\n"
    });
    let bytes = [0xa5u8; 4096];
    for n in [0, 1, 55, 56, 63, 64, 65, 4095, 4096, 4097, 262144, 4194304] {
        let mut h = Sha256::new();
        let mut dex = Sha1::new();
        for _ in 0..n / bytes.len() {
            let block = black_box(&bytes);
            h.update(block);
            dex.update(block);
        }
        let tail = black_box(&bytes[..n % bytes.len()]);
        h.update(tail);
        dex.update(tail);
        write(&h.finalize());
        write(&dex.finalize());
    }
    exit(0)
}
