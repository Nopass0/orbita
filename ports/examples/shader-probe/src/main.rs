#![no_std]
#![no_main]

use orbita_sdk::println;
use shader_probe::{ShaderError, compile_shader, rgba8_bytes};

orbita_sdk::entry! {
    fn main() -> i32 {
        match (compile_shader([1, 1, 1]), compile_shader([0, 1, 1]), rgba8_bytes()) {
            (Ok(words), Err(ShaderError::Validate), Some(4)) => {
                println!("shader probe: {words} SPIR-V words, invalid workgroup rejected, RGBA8 block 4 bytes");
                0
            }
            (valid, invalid, bytes) => {
                println!("shader probe failed: valid={valid:?} invalid={invalid:?} rgba8={bytes:?}");
                1
            }
        }
    }
}
