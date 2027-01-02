//! Validate DEX branches at their original code-unit offsets. Resolve
//! destinations only at verified instruction boundaries after decoding.
use super::*;
use super::map_init::Decoder;

#[derive(Default)]
pub(super) struct Control {
    labels: BTreeMap<usize, u16>,
    jumps: Vec<(usize, usize)>,
}
impl Control {
    pub(super) fn mark(&mut self, c: &Decoder<'_, '_, '_>, pc: usize) -> Result<()> {
        if c.pc != pc
            || self
                .labels
                .insert(pc, u16::try_from(c.ops.len()).map_err(|_| Bad)?)
                .is_some()
        {
            return Err(Bad);
        }
        Ok(())
    }
    fn case(&mut self, c: &mut Decoder<'_, '_, '_>, register: u8, key: i32, to: usize) {
        self.jumps.push((c.ops.len(), to));
        c.emit(Op::Case {
            register,
            key,
            target: 0,
        });
    }
    pub(super) fn sparse(
        &mut self,
        c: &mut Decoder<'_, '_, '_>,
        register: u8,
        table: usize,
        branches: &[(u8, usize)],
    ) -> Result<()> {
        let delta = table.checked_sub(c.pc).ok_or(Bad)?;
        c.require(u16::from_le_bytes([0x2c, register]))?;
        c.require(u16::try_from(delta).map_err(|_| Bad)?)?;
        c.require(0)?;
        for &(value, target) in branches {
            self.case(c, register, i32::from(value), target);
        }
        Ok(())
    }
    pub(super) fn payload(
        self,
        c: &mut Decoder<'_, '_, '_>,
        from: usize,
        branches: &[(u8, usize)],
    ) -> Result<()> {
        if c.pc % 2 != 0 || branches.windows(2).any(|w| w[0].0 >= w[1].0) {
            return Err(Bad);
        }
        c.require(0x0200)?;
        c.require(u16::try_from(branches.len()).map_err(|_| Bad)?)?;
        for &(key, _) in branches {
            c.require(u16::from(key))?;
            c.require(0)?;
        }
        for &(_, target) in branches {
            c.require(u16::try_from(target.checked_sub(from).ok_or(Bad)?).map_err(|_| Bad)?)?;
            c.require(0)?;
        }
        self.resolve(c)
    }
    pub(super) fn branch(
        &mut self,
        c: &mut Decoder<'_, '_, '_>,
        word: u16,
        to: usize,
    ) -> Result<()> {
        let delta = i16::try_from(to as isize - c.pc as isize).map_err(|_| Bad)?;
        let [op, args] = word.to_le_bytes();
        let (condition, left, right) = match op {
            0x32..=0x37 => (op - 0x32, args & 15, Some(args >> 4)),
            0x38..=0x3d => (op - 0x38, args, None),
            _ => return Err(Bad),
        };
        self.jumps.push((c.ops.len(), to));
        c.fixed(
            word,
            Op::If {
                condition,
                left,
                right,
                target: 0,
            },
        )?;
        c.require(delta as u16)
    }
    pub(super) fn jump(
        &mut self,
        c: &mut Decoder<'_, '_, '_>,
        to: usize,
        wide: bool,
    ) -> Result<()> {
        let delta = i16::try_from(to as isize - c.pc as isize).map_err(|_| Bad)?;
        self.jumps.push((c.ops.len(), to));
        if wide {
            c.fixed(0x0029, Op::Goto(0))?;
            c.require(delta as u16)
        } else {
            let short = i8::try_from(delta).map_err(|_| Bad)?;
            c.fixed(u16::from_le_bytes([0x28, short as u8]), Op::Goto(0))
        }
    }
    pub(super) fn resolve(self, c: &mut Decoder<'_, '_, '_>) -> Result<()> {
        for (from, to) in self.jumps {
            let dest = *self.labels.get(&to).ok_or(Bad)?;
            match c.ops.get_mut(from).ok_or(Bad)? {
                Op::If { target, .. } | Op::Case { target, .. } | Op::Goto(target) => {
                    *target = dest
                }
                _ => return Err(Bad),
            }
        }
        Ok(())
    }
}
