#![no_std]
#![no_main]

mod appearance_probe;
mod layout_probe;
mod locale_probe;

use orbita_sdk::println;
use orbita_sdk::sys::{appearance, fs, net, os, time};

orbita_sdk::entry! {
    fn main() -> i32 {
        println!("== orbita sysinfo ==");
        println!("{}", os::info());
        println!("boot ms: {}", time::now_ms());
        if !locale_probe::verify() {
            println!("language catalog SDK: verification failed");
            return 1;
        }
        println!("language catalog SDK: de-DE UTF-8, missing key and malformed input verified");
        if !layout_probe::verify() {
            println!("keyboard layout SDK: verification failed");
            return 1;
        }
        println!("keyboard layout SDK: two independent maps and reserved key rejection verified");
        println!("keyboard registry SDK: distinct selections and rejected replacement verified");
        if !layout_probe::verify_owned() {
            println!("owned keyboard SDK: verification failed");
            return 11;
        }
        println!("owned keyboard SDK: temporary source released and mapping retained");
        if let Some(current) = appearance::snapshot() {
            println!("appearance SDK: theme={} lang={} revision={}",
                     current.appearance.theme.key(), current.appearance.language.key(), current.revision);
            if !appearance_probe::verify(current) {
                println!("appearance SDK override: mismatched system or local preference");
                return 1;
            }
            println!("appearance SDK override: independent, inherited and reset correctly");
        }
        for interface in net::interfaces() {
            println!("net: {}", interface.summary);
        }
        // Stage-D portion 3: a real TCP roundtrip from user space —
        // connect to the kernel's echo service on 127.0.0.1:9090.
        match net::TcpStream::connect("127.0.0.1:9090") {
            Ok(stream) => {
                const PAYLOAD: &[u8] = b"orbita-net";
                const CHUNK: usize = 3;
                let mut echoed = [0u8; PAYLOAD.len()];
                let mut got = 0usize;
                let ready = stream.write(PAYLOAD).is_ok() && matches!(stream.read(&mut []), Ok(0));
                if ready {
                    for _ in 0..12 {
                        let end = (got + CHUNK).min(echoed.len());
                        match stream.read(&mut echoed[got..end]) {
                            Ok(n) if n <= end - got => got += n,
                            _ => break,
                        }
                        if got == echoed.len() {
                            break;
                        }
                    }
                }
                if got == PAYLOAD.len() && echoed == PAYLOAD {
                    println!("[app] net tcp echo ok: {}", core::str::from_utf8(&echoed).unwrap_or("?"));
                    println!("[app] net tcp short reads retained the full stream");
                } else {
                    println!("[app] net tcp echo mismatch ({} bytes)", got);
                }
                stream.close();
            }
            Err(err) => println!("[app] net tcp connect failed: {err:?}"),
        }
        match fs::list_dir("/") {
            Ok(entries) => println!("root entries: {}", entries.join(", ")),
            Err(err) => println!("root listing failed: {err:?}"),
        }
        0
    }
}
