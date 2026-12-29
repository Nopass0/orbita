//! Checked Java longs. Only a complete adjacent pair may cross a call.
//! Read all sources before modifying either destination register.
use super::*;

pub(super) fn words(n: i64) -> [Value; 2] {
    [Value::Low(n as u32), Value::High((n >> 32) as u32)]
}

pub(super) fn value(pair: &[Value]) -> Result<i64> {
    let [Value::Low(low), Value::High(high)] = pair else {
        return Err(Bad);
    };
    Ok(i64::from(*low) | (i64::from(*high) << 32))
}

impl Frame {
    pub(super) fn long(&self, register: u8) -> Result<i64> {
        let i = usize::from(register);
        let [Some(low), Some(high)] = self.regs.get(i..i + 2).ok_or(Bad)? else {
            return Err(Bad);
        };
        value(&[*low, *high])
    }

    pub(super) fn put_long(&mut self, register: u8, n: i64) -> Result<()> {
        let i = usize::from(register);
        self.regs
            .get_mut(i..i + 2)
            .ok_or(Bad)?
            .copy_from_slice(&words(n).map(Some));
        Ok(())
    }

    pub(super) fn arguments(
        &self,
        out: &mut [Value],
        registers: &[u8; 5],
        mut pairs: u8,
    ) -> Result<()> {
        let mut i = 0;
        while i < out.len() {
            let src = registers[i];
            if pairs & (1 << i) != 0 {
                if registers.get(i + 1).copied() != src.checked_add(1) {
                    return Err(Bad);
                }
                out.get_mut(i..i + 2)
                    .ok_or(Bad)?
                    .copy_from_slice(&words(self.long(src)?));
                pairs &= !(1 << i);
                i += 2;
            } else {
                out[i] = self.get(src)?;
                i += 1;
            }
        }
        if pairs != 0 {
            return Err(Bad);
        }
        Ok(())
    }

    #[cfg(not(any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))))]
    pub(super) fn compute_long(&mut self, op: crate::dex::Long) -> Result<()> {
        use crate::dex::Long::*;
        let (dst, result) = match op {
            Const(dst, n) => (dst, n),
            Move(dst, src) => (dst, self.long(src)?),
            Neg(dst, src) => (dst, self.long(src)?.wrapping_neg()),
            Not(dst, src) => (dst, !self.long(src)?),
            FromInt(dst, src) => (dst, i64::from(self.get(src)?.int()?)),
            ToInt(dst, src) => {
                self.put(dst, Value::Int(self.long(src)? as i32));
                return Ok(());
            }
            Compare(dst, a, b) => {
                self.put(dst, Value::Int(self.long(a)?.cmp(&self.long(b)?) as i32));
                return Ok(());
            }
            Math(op, dst, a, b) => {
                let x = self.long(a)?;
                let y = if op >= 8 {
                    i64::from(self.get(b)?.int()?)
                } else {
                    self.long(b)?
                };
                let result = match op {
                    0 => x.wrapping_add(y),
                    1 => x.wrapping_sub(y),
                    2 => x.wrapping_mul(y),
                    3 if y != 0 => x.wrapping_div(y),
                    4 if y != 0 => x.wrapping_rem(y),
                    5 => x & y,
                    6 => x | y,
                    7 => x ^ y,
                    8 => x.wrapping_shl(y as u32),
                    9 => x.wrapping_shr(y as u32),
                    10 => (x as u64).wrapping_shr(y as u32) as i64,
                    _ => return Err(Bad),
                };
                (dst, result)
            }
        };
        self.put_long(dst, result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Package, activity::files::tree::Node, dex::Long};
    use alloc::format;

    fn measure() -> Activity {
        let apk = include_bytes!("../../tests/measure/Measure.apk");
        let pkg = Package::inspect(apk.to_vec()).unwrap();
        pkg.installable().unwrap();
        assert!(pkg.info().permissions.is_empty());
        pkg.with_language("en").launch().unwrap()
    }

    #[test]
    fn d8_measure_requires_a_confirmed_png_and_separate_tap_to_save_length() {
        let mut app = measure();
        assert_eq!(app.views()[0].text, "Measure a PNG file");
        app.click(3).unwrap();
        assert!(!app.needs_save());
        app.click(2).unwrap();
        assert_eq!(app.media_request().unwrap().mime(), "image/png");
        app.media_result(None).unwrap();
        assert_eq!(app.views()[0].text, "No file selected");
        app.click(3).unwrap();
        assert!(!app.needs_save());
        let image = include_bytes!("../../tests/counter/alias.png");
        for length in [image.len(), 177_777, MAX_DROP_BYTES] {
            let mut data = image.to_vec();
            data.resize(length, 0);
            let before = app.state.preferences.files.clone();
            app.click(2).unwrap();
            app.media_result(Some(("image/png", data))).unwrap();
            assert!(app.media_result(None).is_err());
            // 128,000 bits per second is exactly 16 bytes per millisecond.
            let size = format!("{length} bytes");
            let time = format!("{} ms at 128 kb/s", length.div_ceil(16));
            assert_eq!(app.views()[0].text, size);
            assert_eq!(app.views()[1].text, time);
            assert_eq!(app.state.preferences.files, before);
            app.click(3).unwrap();
            assert_eq!(app.views()[1].text, "Saved size.txt");
            assert!(app.needs_save());
            assert_eq!(app.state.preferences.files.len(), 1);
            let report = format!("{size}\n{time}\n");
            assert_eq!(
                app.state.preferences.files["size.txt"],
                Node::File(Arc::new(report.into_bytes()))
            );
        }
    }

    #[test]
    fn wide_arguments_refuse_splits_and_half_reads() {
        let app = measure();
        let mut f = Frame::new(&app.program, app.state.screen.init, &[Value::This]).unwrap();
        f.put_long(1, i64::MIN + 12).unwrap();
        assert_eq!(f.get(1), Err(Bad));
        assert_eq!(f.get(2), Err(Bad));
        let mut out = [Value::Int(0); 2];
        f.arguments(&mut out, &[1, 2, 0, 0, 0], 1).unwrap();
        assert_eq!(value(&out), Ok(i64::MIN + 12));
        for (mask, pair) in [(1, [1, 3]), (0, [1, 2]), (1, [2, 1]), (2, [1, 2])] {
            assert!(
                f.arguments(&mut out, &[pair[0], pair[1], 0, 0, 0], mask)
                    .is_err()
            );
        }
        f.compute_long(Long::Move(2, 1)).unwrap();
        assert_eq!(f.long(2), Ok(i64::MIN + 12));
        assert_eq!(f.long(1), Err(Bad));
        f.put(3, Value::Int(-1));
        assert_eq!(f.long(2), Err(Bad));
        assert!(f.put_long(47, 12).is_err());
    }
}
