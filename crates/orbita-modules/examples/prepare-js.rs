//! Split long blocks in the trusted QuickJS reactor before compression.
//!
//! Wasmi 2 meters a whole enclosing block at entry, including untaken arms
//! of a nested switch. On the portable QuickJS dispatch this can bill an
//! entire opcode table for a single opcode. An empty-signature loop with
//! **no branches to it** starts a new fuel block and falls through exactly
//! once. This is a host build step, never used on a page or an extension.

#![forbid(unsafe_code)]
use std::{env, error::Error, fs};
use wasmparser::{
    BlockType, Operator as Op, Parser, Payload, ValidPayload, Validator, WasmFeatures,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MIN_BODY: usize = 6 * 1024;

fn unsigned(out: &mut Vec<u8>, mut n: u32) {
    while n >= 128 {
        out.push(n as u8 | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

// Every true bit denotes one new loop *inside* that original frame.
// Keep the target of each branch pointing to the same original frame.
fn adjust(frames: &[bool], depth: u32) -> Result<u32> {
    let i = frames
        .len()
        .checked_sub(depth as usize + 1)
        .ok_or("invalid branch depth")?;
    Ok(depth + frames[i..].iter().filter(|&&b| b).count() as u32)
}

fn prepare(raw: &[u8], min_body: usize) -> Result<(Vec<u8>, usize)> {
    if raw.len() > MAX_BYTES {
        return Err("oversize reactor".into());
    }
    // Wasm 2 has exactly br, br_if and br_table for depth-based branches.
    // Reject subsequent control-flow proposals until explicitly handled.
    let mut validator = Validator::new_with_features(WasmFeatures::WASM2);
    let mut section = None;
    let mut code = Vec::new();
    let mut splits = 0usize;
    for item in Parser::new(0).parse_all(raw) {
        let item = item?;
        if let Payload::CodeSectionStart { count, range, .. } = &item {
            section = Some(range.clone());
            unsigned(&mut code, *count);
        }
        let ValidPayload::Func(f, body) = validator.payload(&item)? else {
            continue;
        };
        let mut vm = f.into_validator(Default::default());
        if body.range().len() < min_body {
            vm.validate(&body)?;
            unsigned(&mut code, body.range().len() as u32);
            code.extend_from_slice(&raw[body.range()]);
            continue;
        }
        let mut input = body.get_binary_reader();
        vm.read_locals(&mut input)?;
        let mut out = raw[body.range().start..input.original_position()].to_vec();
        let mut frames = vec![false];
        while !input.eof() {
            let start = input.original_position();
            let op = input.read_operator()?;
            let end = input.original_position();
            vm.op(start, &op)?;
            match &op {
                Op::Br { relative_depth } | Op::BrIf { relative_depth } => {
                    out.push(raw[start]);
                    unsigned(&mut out, adjust(&frames, *relative_depth)?);
                }
                Op::BrTable { targets } => {
                    out.push(raw[start]);
                    unsigned(&mut out, targets.len());
                    for target in targets.targets() {
                        unsigned(&mut out, adjust(&frames, target?)?);
                    }
                    unsigned(&mut out, adjust(&frames, targets.default())?);
                }
                _ => {
                    match op {
                        Op::End | Op::Else => {
                            let frame = frames.last_mut().ok_or("missing frame")?;
                            if *frame {
                                out.push(0x0b); // end the added loop
                                *frame = false;
                            }
                            if matches!(op, Op::End) {
                                frames.pop();
                            }
                        }
                        Op::If { .. } | Op::Block { .. } | Op::Loop { .. } => frames.push(false),
                        _ => {}
                    }
                    out.extend_from_slice(&raw[start..end]);
                }
            }
            // No values may be hidden from the next instruction, transferred
            // across the new frame or needed as results on fallthrough.
            if matches!(op, Op::End | Op::BrIf { .. })
                && !input.eof()
                && !matches!(raw[end], 0x05 | 0x0b)
                && let Some(split) = frames.last_mut()
                && !*split
                && let Some(frame) = vm.get_control_frame(0)
                && !frame.unreachable
                && frame.block_type == BlockType::Empty
                && vm.operand_stack_height() == frame.height as u32
            {
                out.extend_from_slice(&[0x03, 0x40]); // loop (no parameters or results)
                *split = true;
                splits += 1;
            }
        }
        vm.finish(input.original_position())?;
        unsigned(&mut code, out.len() as u32);
        code.extend_from_slice(&out);
    }
    // LLVM's final, stripped reactor uses a canonical section length.
    let section = section.ok_or("missing code section")?;
    let mut size = Vec::new();
    unsigned(&mut size, section.len() as u32);
    let start = section
        .start
        .checked_sub(size.len())
        .ok_or("invalid length")?;
    if raw[start..section.start] != size || start == 0 || raw[start - 1] != 10 {
        return Err("noncanonical code section".into());
    }
    let mut output = raw[..start].to_vec();
    unsigned(&mut output, code.len() as u32);
    output.extend_from_slice(&code);
    output.extend_from_slice(&raw[section.end..]);
    if output.len() > MAX_BYTES {
        return Err("oversize transformed reactor".into());
    }
    Validator::new_with_features(WasmFeatures::WASM2).validate_all(&output)?;
    Ok((output, splits))
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().collect();
    if args.len() != 3 || args[1] == args[2] {
        return Err("expected separate input.wasm and output.wasm paths".into());
    }
    let raw = fs::read(&args[1])?;
    let (output, splits) = prepare(&raw, MIN_BODY)?;
    if splits == 0 {
        return Err("expected a large QuickJS dispatch function".into());
    }
    fs::write(&args[2], &output)?;
    println!(
        "QuickJS metering: {splits} splits, {} -> {} bytes",
        raw.len(),
        output.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbita_modules::{Assembler, evaluate_binary};
    use std::task::Poll;

    fn assemble(source: &str) -> Vec<u8> {
        let mut compiler = Assembler::start(source).unwrap();
        loop {
            if let Poll::Ready(output) = compiler.step() {
                return output.unwrap();
            }
        }
    }

    #[test]
    fn preserves_loop_backedges_block_exits_and_table_targets() {
        let raw = assemble(
            r#"(module
            (func (export "run") (param $n i32) (result i32) (local $out i32)
                block $done
                    loop $again
                        local.get $n i32.eqz br_if $done
                        block $even
                            block $odd
                                block end
                                local.get $n i32.const 3 i32.and
                                br_table $done $odd $even $odd
                            end
                            local.get $out i32.const 3 i32.add local.set $out
                            local.get $n i32.const 1 i32.sub local.set $n
                            br $again
                        end
                        local.get $out i32.const 2 i32.add local.set $out
                        local.get $n i32.const 1 i32.sub local.set $n
                        br $again
                    end
                end
                local.get $out))"#,
        );
        let (changed, count) = prepare(&raw, 0).unwrap();
        assert!(count >= 3);
        for input in 0..10 {
            assert_eq!(
                evaluate_binary(&raw, input),
                evaluate_binary(&changed, input)
            );
        }
        assert_eq!(evaluate_binary(&changed, 3).unwrap().value, 8);
        assert_eq!(prepare(&raw, MIN_BODY).unwrap(), (raw, 0));
    }

    #[test]
    fn respects_else_and_values_left_on_the_stack() {
        let raw = assemble(
            r#"(module
            (func (export "run") (param $n i32) (result i32)
                block $exit
                    local.get $n if
                        block end
                        i32.const 7 local.set $n
                    else
                        block end
                        i32.const 18 local.set $n
                    end
                    local.get $n
                    block end
                    i32.const 5 i32.add local.set $n
                end
                local.get $n))"#,
        );
        let (changed, count) = prepare(&raw, 0).unwrap();
        assert!(count >= 2);
        assert_eq!(evaluate_binary(&changed, 0).unwrap().value, 23);
        assert_eq!(evaluate_binary(&changed, 1).unwrap().value, 12);
        assert!(prepare(&raw[..raw.len() - 1], 0).is_err());
        assert!(prepare(&[], 0).is_err());
    }
}
