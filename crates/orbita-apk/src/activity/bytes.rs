//! Byte buffers are local to a bounded event. No exposed integer offsets
//! are host pointers; lengths, ranges and allocation budgets are checked
//! even if a malformed DEX instruction bypasses the Java type checker.
use super::*;
use crate::dex::{ByteOp, Encoding};
use core::ops::Range;

mod output;
mod slots;

impl Frame {
    // Constructors replace all aliases in the current frame. Pending
    // references cannot be stored in fields, arrays, or collections.
    pub(super) fn complete_string(&mut self, pending: Value, value: Value) {
        for slot in &mut self.regs {
            if *slot == Some(pending) {
                *slot = Some(value);
            }
        }
    }
}

const SLOTS: usize = 16;
pub(super) const MAX_LEN: usize = 16 * 1024;

fn index(value: Value) -> Result<usize> {
    usize::try_from(value.int()?).map_err(|_| Bad)
}

fn range(size: usize, args: &[Value]) -> Result<Range<usize>> {
    match args {
        [] => Ok(0..size),
        &[offset, length] => {
            let start = index(offset)?;
            let end = start.checked_add(index(length)?).ok_or(Bad)?;
            if end > size {
                return Err(Bad);
            }
            Ok(start..end)
        }
        _ => Err(Bad),
    }
}

impl Budget {
    pub(super) fn new_bytes(&mut self, size: Value) -> Result<Value> {
        let n = index(size)?;
        let slot = self.byte_slot(n)?;
        self.bytes[usize::from(slot)].resize(n, 0);
        Ok(Value::Bytes(slot))
    }

    // Charge the complete allocation before retaining an event-local
    // array. An instance-owned int[] has a distinct handle and lifetime.
    pub(super) fn new_int_array(&mut self, size: Value) -> Result<Value> {
        let n = index(size)?;
        self.reserve_ints(n)?;
        let slot = self.int_arrays.len() as u8;
        self.int_arrays.push(vec![0; n]);
        Ok(Value::IntArray(slot))
    }

    pub(super) fn int_array(&self, id: u8) -> Result<&[i32]> {
        self.int_arrays
            .get(usize::from(id))
            .map(Vec::as_slice)
            .ok_or(Bad)
    }

    pub(super) fn put_array_int(&mut self, array: Value, at: Value, value: Value) -> Result<()> {
        let Value::IntArray(id) = array else {
            return Err(Bad);
        };
        let buf = self.int_arrays.get_mut(usize::from(id)).ok_or(Bad)?;
        *buf.get_mut(index(at)?).ok_or(Bad)? = value.int()?;
        Ok(())
    }

    // Use the callee's declaration, not the caller's idea of a buffer.
    // A null reference is legal until a method dereferences it.
    pub(super) fn array_arguments(
        &self,
        (bytes, ints, chars): (u8, u8, u8),
        args: &[Value],
    ) -> Result<()> {
        if bytes & ints != 0 || (bytes | ints) & chars != 0 {
            return Err(Bad);
        }
        let mut remaining = bytes | ints | chars;
        while remaining != 0 {
            let i = remaining.trailing_zeros() as usize;
            let bit = 1 << i;
            match *args.get(i).ok_or(Bad)? {
                Value::Int(0) => (),
                Value::Bytes(id) if bytes & bit != 0 => {
                    self.bytes(id)?;
                }
                Value::Chars(id) if chars & bit != 0 => {
                    self.chars(id)?;
                }
                Value::IntArray(id) if ints & bit != 0 => {
                    self.int_array(id)?;
                }
                _ => return Err(Bad),
            }
            remaining &= !bit;
        }
        Ok(())
    }

    pub(super) fn new_string(&mut self) -> Result<Value> {
        let id = self.strings;
        self.strings = id.checked_add(1).ok_or(Error::Budget)?;
        Ok(Value::NewString(id))
    }

    pub(super) fn bytes(&self, id: u8) -> Result<&[u8]> {
        self.bytes
            .get(usize::from(id))
            .map(Vec::as_slice)
            .ok_or(Bad)
    }

    pub(super) fn get_byte(&self, array: Value, at: Value) -> Result<Value> {
        let Value::Bytes(id) = array else {
            return Err(Bad);
        };
        let byte = self.bytes(id)?.get(index(at)?).ok_or(Bad)?;
        Ok(Value::Int(i32::from(*byte as i8)))
    }

    pub(super) fn put_byte(&mut self, array: Value, at: Value, value: Value) -> Result<()> {
        let Value::Bytes(id) = array else {
            return Err(Bad);
        };
        let buf = self.bytes.get_mut(usize::from(id)).ok_or(Bad)?;
        *buf.get_mut(index(at)?).ok_or(Bad)? = value.int()? as u8;
        Ok(())
    }

    /// Validate the whole region and reserve the work before advancing a
    /// cursor or modifying a stream. The same limit applies to repeated I/O.
    pub(super) fn block(&mut self, args: &[Value]) -> Result<(usize, Range<usize>)> {
        let block = self.checked_block(args)?;
        self.charge(block.1.len())?;
        Ok(block)
    }

    // The package installer separately bounds the sequential I/O to a
    // single source. Both paths must validate identical signed ranges.
    pub(super) fn checked_block(&self, args: &[Value]) -> Result<(usize, Range<usize>)> {
        let &[Value::Bytes(id), ref tail @ ..] = args else {
            return Err(Bad);
        };
        Ok((usize::from(id), range(self.bytes(id)?.len(), tail)?))
    }
}

/// Java InputStream.read distinguishes an empty requested range from EOF.
pub(super) fn read(dst: &mut [u8], src: &[u8], pos: &mut usize) -> Result<Value> {
    let source = src.get(*pos..).ok_or(Bad)?;
    let amount = dst.len().min(source.len());
    if !dst.is_empty() && amount == 0 {
        return Ok(Value::Int(-1));
    }
    dst[..amount].copy_from_slice(&source[..amount]);
    *pos += amount;
    Ok(Value::Int(amount as i32))
}

fn utf8(p: &Program, state: &State, value: Value, b: &mut Budget) -> Result<bool> {
    let name = value.string_ref(p, state)?;
    b.charge(name.len())?;
    Ok(name.eq_ignore_ascii_case("UTF-8") || name.eq_ignore_ascii_case("UTF8"))
}

impl State {
    pub(super) fn byte_call(
        &mut self,
        p: &Program,
        op: ByteOp,
        args: &[Value],
        b: &mut Budget,
        frame: &mut Frame,
    ) -> Result<Option<Value>> {
        use ByteOp::*;
        use Value::{Int, Utf8};
        let result = match (op, args) {
            (
                BufferInit | BufferWriteByte | BufferWrite | BufferArray | BufferReset | BufferSize
                | BufferClose,
                _,
            ) => return b.output(op, args),
            (Default, []) => Utf8,
            (IsSupported, &[name]) => Int(i32::from(utf8(p, self, name, b)?)),
            (ForName, &[name]) if utf8(p, self, name, b)? => Utf8,
            (Name, [Utf8]) => Value::Platform("UTF-8"),
            (Equals, [Utf8, other]) => Int(i32::from(*other == Utf8)),
            (Encode(encoding) | Decode(encoding), &[first, ref tail @ ..]) => {
                // Keep Charset and String overloads distinct even for ill-typed input.
                let tail = match (encoding, tail) {
                    (Encoding::Platform, args) => args,
                    (Encoding::Charset, [args @ .., Utf8]) => args,
                    (Encoding::Named, [args @ .., name]) => {
                        if !utf8(p, self, *name, b)? {
                            return Err(Error::Framework);
                        }
                        args
                    }
                    _ => return Err(Bad),
                };
                if matches!(op, Encode(_)) && tail.is_empty() {
                    let text = first.string_ref(p, self)?;
                    let slot = b.byte_slot(text.len())?;
                    b.bytes[usize::from(slot)].extend_from_slice(text.as_bytes());
                    Value::Bytes(slot)
                } else if matches!(op, Decode(_)) && matches!(first, Value::NewString(_)) {
                    let (id, range) = b.block(tail)?;
                    let text = String::from_utf8_lossy(&b.bytes[id][range]);
                    if !preferences::plain(&text) {
                        return Err(Error::Limit);
                    }
                    let value = self.keep_text(&text, &mut b.live)?;
                    frame.complete_string(first, value);
                    return Ok(None);
                } else {
                    return Err(Bad);
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Value::Int;

    fn launch() -> Activity {
        crate::Package::inspect(include_bytes!("../../tests/bytes/Bytes.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    #[test]
    fn private_file_block_round_trip_uses_utf8_even_with_offset() {
        let mut app = launch();
        assert_eq!(app.views()[1].text, "Empty");
        app.click(2).unwrap();
        assert_eq!(app.views()[1].text, "Привет, Orbita!");
        let files::tree::Node::File(data) = &app.state.preferences.files["note.txt"] else {
            panic!()
        };
        assert_eq!(data.as_slice(), "Привет, Orbita!".as_bytes());
    }

    #[test]
    fn utf8_aliases_are_explicit_and_bytes_do_not_escape_a_failed_budget() {
        use ByteOp::*;
        use Value::{Platform, Utf8};
        let mut app = launch();
        let p = &app.program;
        let s = &mut app.state;
        let mut b = Budget::new(s).unwrap();
        let mut frame = Frame::new(p, p.screens[&p.entry].create, &[Value::This, Int(0)]).unwrap();
        let text = Platform("hi");
        let name = Platform("UtF8");
        let mut call = |op, args: &[Value]| s.byte_call(p, op, args, &mut b, &mut frame);
        assert_eq!(call(Default, &[]), Ok(Some(Utf8)));
        assert_eq!(call(IsSupported, &[Platform("latin1")]), Ok(Some(Int(0))));
        assert_eq!(call(ForName, &[name]), Ok(Some(Utf8)));
        assert_eq!(call(Name, &[Utf8]), Ok(Some(Platform("UTF-8"))));
        assert_eq!(call(Equals, &[Utf8, Utf8]), Ok(Some(Int(1))));
        assert!(call(Encode(Encoding::Named), &[text, Utf8]).is_err());
        assert!(call(Encode(Encoding::Charset), &[text, name]).is_err());
        assert!(call(Encode(Encoding::Named), &[text, Platform("bad")]).is_err());
        let id = call(Encode(Encoding::Named), &[text, name])
            .unwrap()
            .unwrap();
        b.put_byte(id, Int(0), Int(255)).unwrap();
        let target = b.new_string().unwrap();
        frame.put(0, target);
        frame.put(1, target);
        assert_eq!(
            s.byte_call(
                p,
                Decode(Encoding::Named),
                &[target, id, name],
                &mut b,
                &mut frame
            ),
            Ok(None)
        );
        let resolved = frame.get(0).unwrap();
        assert_eq!(frame.get(1), Ok(resolved));
        assert_eq!(resolved.string_ref(p, s).unwrap(), "�i");
        b.text_bytes = 1;
        assert_eq!(b.block(&[id]), Err(Error::Budget));
        assert_eq!(b.new_bytes(Int(2)), Err(Error::Budget));
        assert_eq!(b.bytes, [vec![255, b'i']]);
        assert_eq!(b.text_bytes, 1);
    }

    #[test]
    fn byte_region_is_checked_before_reads_and_zero_length_is_not_eof() {
        let app = launch();
        let mut b = Budget::new(&app.state).unwrap();
        let array = b.new_bytes(Int(4)).unwrap();
        for args in [
            [array, Int(-1), Int(4)],
            [array, Int(1), Int(4)],
            [array, Int(4), Int(-1)],
            [array, Int(i32::MAX), Int(1)],
            [Int(0), Int(0), Int(1)],
        ] {
            assert!(b.block(&args).is_err());
        }
        let (id, r) = b.block(&[array, Int(1), Int(3)]).unwrap();
        let mut position = 0;
        assert_eq!(
            read(&mut b.bytes[id][r], &[255, 128], &mut position),
            Ok(Int(2))
        );
        assert_eq!(b.bytes[id], [0, 255, 128, 0]);
        assert_eq!(b.get_byte(array, Int(1)), Ok(Int(-1)));
        assert_eq!(b.get_byte(array, Int(2)), Ok(Int(-128)));
        assert_eq!(read(&mut [], &[255, 128], &mut position), Ok(Int(0)));
        assert_eq!(
            read(&mut b.bytes[id], &[255, 128], &mut position),
            Ok(Int(-1))
        );
        assert_eq!(position, 2);
        assert!(b.put_byte(array, Int(-1), Int(4)).is_err());
        assert!(b.put_byte(array, Int(4), Int(4)).is_err());
        assert_eq!(b.bytes[id], [0, 255, 128, 0]);
        assert!(b.new_bytes(Int(-1)).is_err());
        assert!(b.new_bytes(Int(i32::MAX)).is_err());
        assert!(b.new_bytes(Int(MAX_LEN as i32 + 1)).is_err());
        for _ in 1..SLOTS {
            b.new_bytes(Int(0)).unwrap();
        }
        assert_eq!(b.new_bytes(Int(0)), Err(Error::Budget));
    }
}
