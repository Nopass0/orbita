//! Control flow for the checked sparse character switch. A key and its
//! signed target are validated independently of the native layout. Resolve
//! targets to instruction indices only after the final block is decoded.
use super::*;

pub(super) const BRANCHES: [(u8, usize); 21] = [
    (b'\'', 494),
    (b'D', 482),
    (b'E', 463),
    (b'F', 450),
    (b'G', 437),
    (b'H', 424),
    (b'K', 410),
    (b'L', 367),
    (b'M', 324),
    (b'S', 310),
    (b'W', 298),
    (b'Z', 279),
    (b'a', 264),
    (b'd', 251),
    (b'h', 232),
    (b'k', 213),
    (b'm', 199),
    (b's', 185),
    (b'w', 172),
    (b'y', 146),
    (b'z', 108),
];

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
    fn block(&mut self, c: &mut Decoder<'_, '_, '_>, pc: usize) -> Result<()> {
        self.mark(c, pc)?;
        save(c)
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
            0x33..=0x37 => (op - 0x32, args & 15, Some(args >> 4)),
            0x39 => (1, args, None),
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
    fn append(&mut self, c: &mut Decoder<'_, '_, '_>, reg: u8) -> Result<()> {
        c.fixed(
            u16::from_le_bytes([0x07, (reg << 4) | 10]),
            Op::Move(10, reg),
        )?;
        small(c, 1, 1)?;
        self.jump(c, 526, c.pc < 436)
    }
    fn switch(&mut self, c: &mut Decoder<'_, '_, '_>) -> Result<()> {
        if c.pc != 78 {
            return Err(Bad);
        }
        c.require(0x102c)?;
        c.require(544 - 78)?;
        c.require(0)?;
        for (value, target) in BRANCHES {
            self.jumps.push((c.ops.len(), target));
            c.emit(Op::Case {
                register: 16,
                key: i32::from(value),
                target: 0,
            });
        }
        Ok(())
    }
    fn finish(self, c: &mut Decoder<'_, '_, '_>) -> Result<()> {
        if c.pc != 543 || c.ops.len() != 328 {
            return Err(Bad);
        }
        c.require(0)?; // alignment
        c.require(0x0200)?;
        c.require(BRANCHES.len() as u16)?;
        for (key, _) in BRANCHES {
            c.require(u16::from(key))?;
            c.require(0)?;
        }
        for (_, target) in BRANCHES {
            c.require((target - 78) as u16)?;
            c.require(0)?;
        }
        self.resolve(c)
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

fn wide_move(c: &mut Decoder<'_, '_, '_>, dst: u8, src: u8) -> Result<()> {
    c.fixed(u16::from_le_bytes([8, dst]), Op::Move(dst, src))?;
    c.require(u16::from(src))
}
fn save(c: &mut Decoder<'_, '_, '_>) -> Result<()> {
    wide_move(c, 17, 1)?;
    wide_move(c, 18, 6)
}
pub(super) fn small(c: &mut Decoder<'_, '_, '_>, dst: u8, n: u8) -> Result<()> {
    if n < 8 {
        c.fixed(
            u16::from_le_bytes([0x12, (n << 4) | dst]),
            Op::Const(dst, i32::from(n)),
        )
    } else {
        c.fixed(
            u16::from_le_bytes([0x13, dst]),
            Op::Const(dst, i32::from(n)),
        )?;
        c.require(u16::from(n))
    }
}
fn constant(c: &mut Decoder<'_, '_, '_>, bound: &Bound, key: &str) -> Result<()> {
    let field = *bound.constants.get(key).ok_or(Bad)?;
    c.fixed(
        0x0162,
        Op::Startup(StartupOp::ReadStatic {
            dst: 1,
            field,
            opcode: 0x62,
        }),
    )?;
    c.require(field)
}

impl Bound {
    fn allocate(&self, c: &mut Decoder<'_, '_, '_>, dst: u8, key: &str) -> Result<()> {
        let (kind, name, _) = self.classes.get(key).ok_or(Bad)?;
        if *kind != c.allocate(dst, name)? {
            return Err(Bad);
        }
        Ok(())
    }
    fn construct(
        &self,
        c: &mut Decoder<'_, '_, '_>,
        key: &str,
        regs: &[u8],
        sig: &str,
    ) -> Result<()> {
        let (_, name, method) = self.classes.get(key).ok_or(Bad)?;
        if *method != c.invoke(0x70, regs, name, "<init>", sig)? {
            return Err(Bad);
        }
        Ok(())
    }
}

fn result(c: &mut Decoder<'_, '_, '_>, dst: u8) -> Result<()> {
    c.fixed(u16::from_le_bytes([0x0c, dst]), Op::Result(dst))
}
pub(super) fn decode(
    c: &mut Decoder<'_, '_, '_>,
    bound: &Bound,
    owner: &str,
    fields: [u16; 3],
    length: usize,
    token: usize,
    number: usize,
) -> Result<(usize, usize, usize)> {
    let mut flow = Control::default();
    flow.mark(c, 48)?;
    flow.branch(c, 0x9c35, 538)?;
    small(c, 13, 0)?;
    c.fixed(0x0c4b, Op::PutArrayInt(12, 11, 13))?;
    c.require(0x0d0b)?;
    member(c, 14, fields[0])?;
    if token != c.invoke(0x6e, &[0, 14, 11], owner, "parseToken", TOKEN)? {
        return Err(Bad);
    }
    result(c, 14)?;
    c.fixed(0x0c44, Op::GetInt(12, 11, 13))?;
    c.require(0x0d0b)?;
    if length != c.invoke(0x6e, &[14], STRING, "length", "()I")? {
        return Err(Bad);
    }
    c.fixed(0x0f0a, Op::Result(15))?;
    flow.branch(c, 0x0f39, 73)?;
    save(c)?;
    flow.jump(c, 542, true)?;
    flow.mark(c, 73)?;
    let char_at = c.invoke(0x6e, &[14, 13], STRING, "charAt", "(I)C")?;
    c.fixed(0x100a, Op::Result(16))?;
    small(c, 13, 4)?;
    flow.switch(c)?;

    // The default arm constructs and throws a real exception.
    save(c)?;
    c.allocate(1, ARGUMENT)?;
    c.allocate(6, BUILDER)?;
    c.invoke(0x70, &[6], BUILDER, "<init>", "()V")?;
    let message = c.label(10)?;
    if c.labels.get(&message).map(String::as_str) != Some("Illegal pattern component: ") {
        return Err(Bad);
    }
    for reg in [10, 14] {
        c.invoke(
            0x6e,
            &[6, reg],
            BUILDER,
            "append",
            "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
        )?;
    }
    c.invoke(0x6e, &[6], BUILDER, "toString", "()Ljava/lang/String;")?;
    result(c, 6)?;
    c.invoke(0x70, &[1, 6], ARGUMENT, "<init>", "(Ljava/lang/String;)V")?;
    c.fixed(0x0127, Op::Startup(StartupOp::Throw(1, 107)))?;

    let number_sig = alloc::format!("(II){}", bound.number);
    let select = |c: &mut Decoder<'_, '_, '_>, a, b, dst| -> Result<()> {
        if number != c.invoke(0x6e, &[0, a, b], owner, "selectNumberRule", &number_sig)? {
            return Err(Bad);
        }
        result(c, dst)
    };
    let numeric = |c: &mut Decoder<'_, '_, '_>, flow: &mut Control, pc, n| -> Result<()> {
        flow.block(c, pc)?;
        small(c, 1, n)?;
        select(c, 1, 15, 1)?;
        flow.append(c, 1)
    };
    const TEXT: &str = "(I[Ljava/lang/String;)V";
    const TZ: &str = "(Ljava/util/TimeZone;Ljava/util/Locale;I)V";
    let text = |c: &mut Decoder<'_, '_, '_>, flow: &mut Control, n, words| -> Result<()> {
        bound.allocate(c, 1, "TextField")?;
        small(c, 6, n)?;
        bound.construct(c, "TextField", &[1, 6, words], TEXT)?;
        flow.append(c, 1)
    };

    // Long and short time-zone names.
    flow.mark(c, 108)?;
    flow.branch(c, 0xdf34, 128)?;
    bound.allocate(c, 13, "TimeZoneNameRule")?;
    wide_move(c, 17, 1)?;
    member(c, 1, fields[1])?;
    wide_move(c, 18, 6)?;
    member(c, 6, fields[2])?;
    bound.construct(c, "TimeZoneNameRule", &[13, 1, 6, 10], TZ)?;
    c.fixed(0xd107, Op::Move(1, 13))?;
    flow.append(c, 1)?;
    flow.block(c, 128)?;
    bound.allocate(c, 1, "TimeZoneNameRule")?;
    member(c, 6, fields[1])?;
    member(c, 13, fields[2])?;
    small(c, 10, 0)?;
    bound.construct(c, "TimeZoneNameRule", &[1, 6, 13, 10], TZ)?;
    flow.append(c, 1)?;

    // Years, weeks, seconds, minutes and both hour ranges.
    flow.block(c, 146)?;
    small(c, 1, 2)?;
    flow.branch(c, 0x1f33, 159)?;
    constant(c, bound, "TwoDigitYearField")?;
    flow.append(c, 1)?;
    flow.mark(c, 159)?;
    flow.branch(c, 0xdf35, 162)?;
    flow.jump(c, 163, false)?;
    flow.mark(c, 162)?;
    c.fixed(0xfd01, Op::Move(13, 15))?;
    flow.mark(c, 163)?;
    small(c, 1, 1)?;
    select(c, 1, 13, 6)?;
    flow.append(c, 6)?;
    for (pc, field) in [(172, 3), (185, 13), (199, 12)] {
        numeric(c, &mut flow, pc, field)?;
    }
    let number_ctor = alloc::format!("({})V", bound.number);
    for (pc, key, n) in [
        (213, "TwentyFourHourField", 11),
        (232, "TwelveHourField", 10),
    ] {
        flow.block(c, pc)?;
        bound.allocate(c, 1, key)?;
        small(c, 6, n)?;
        select(c, 6, 15, 6)?;
        bound.construct(c, key, &[1, 6], &number_ctor)?;
        flow.append(c, 1)?;
    }
    numeric(c, &mut flow, 251, 5)?;
    flow.block(c, 264)?;
    text(c, &mut flow, 9, 8)?;
    flow.block(c, 279)?;
    small(c, 1, 1)?;
    flow.branch(c, 0x1f33, 292)?;
    constant(c, bound, "NoColon")?;
    flow.append(c, 1)?;
    flow.mark(c, 292)?;
    constant(c, bound, "Colon")?;
    flow.append(c, 1)?;
    flow.block(c, 298)?;
    select(c, 13, 15, 1)?;
    flow.append(c, 1)?;
    numeric(c, &mut flow, 310, 14)?;

    // Format and stand-alone month names share the same four branches.
    for base in [324, 367] {
        flow.block(c, base)?;
        flow.branch(c, 0xdf34, base + 16)?;
        text(c, &mut flow, 2, 4)?;
        flow.mark(c, base + 16)?;
        small(c, 6, 2)?;
        small(c, 1, 3)?;
        flow.branch(c, 0x1f33, base + 29)?;
        bound.allocate(c, 1, "TextField")?;
        bound.construct(c, "TextField", &[1, 6, 5], TEXT)?;
        flow.append(c, 1)?;
        flow.mark(c, base + 29)?;
        flow.branch(c, 0x6f33, base + 37)?;
        constant(c, bound, "TwoDigitMonthField")?;
        flow.append(c, 1)?;
        flow.mark(c, base + 37)?;
        constant(c, bound, "UnpaddedMonthField")?;
        flow.append(c, 1)?;
    }
    numeric(c, &mut flow, 410, 10)?;
    numeric(c, &mut flow, 424, 11)?;
    flow.block(c, 437)?;
    text(c, &mut flow, 0, 3)?;
    numeric(c, &mut flow, 450, 8)?;
    flow.block(c, 463)?;
    bound.allocate(c, 1, "TextField")?;
    small(c, 6, 7)?;
    flow.branch(c, 0xdf35, 474)?;
    c.fixed(0x7a07, Op::Move(10, 7))?;
    flow.jump(c, 476, false)?;
    flow.mark(c, 474)?;
    wide_move(c, 10, 18)?;
    flow.mark(c, 476)?;
    bound.construct(c, "TextField", &[1, 6, 10], TEXT)?;
    flow.append(c, 1)?;
    numeric(c, &mut flow, 482, 6)?;

    // A literal is either a single UTF-16 unit or a string.
    flow.block(c, 494)?;
    small(c, 1, 1)?;
    let substring = c.invoke(0x6e, &[14, 1], STRING, "substring", "(I)Ljava/lang/String;")?;
    result(c, 6)?;
    if c.invoke(0x6e, &[6], STRING, "length", "()I")? != length {
        return Err(Bad);
    }
    c.fixed(0x0a0a, Op::Result(10))?;
    flow.branch(c, 0x1a33, 520)?;
    bound.allocate(c, 10, "CharacterLiteral")?;
    small(c, 13, 0)?;
    if c.invoke(0x6e, &[6, 13], STRING, "charAt", "(I)C")? != char_at {
        return Err(Bad);
    }
    c.fixed(0x0d0a, Op::Result(13))?;
    bound.construct(c, "CharacterLiteral", &[10, 13], "(C)V")?;
    flow.jump(c, 526, false)?;
    flow.mark(c, 520)?;
    bound.allocate(c, 10, "StringLiteral")?;
    bound.construct(c, "StringLiteral", &[10, 6], "(Ljava/lang/String;)V")?;
    c.fixed(0, Op::Nop)?;
    flow.mark(c, 526)?;
    let add = c.invoke(0x72, &[2, 10], LIST, "add", "(Ljava/lang/Object;)Z")?;
    c.fixed(
        0x0cd8,
        Op::Literal {
            operation: 0,
            dst: 12,
            left: 12,
            right: 1,
        },
    )?;
    c.require(0x010c)?;
    wide_move(c, 1, 17)?;
    wide_move(c, 6, 18)?;
    small(c, 10, 1)?;
    flow.jump(c, 48, true)?;
    flow.block(c, 538)?;
    flow.mark(c, 542)?;
    c.fixed(0x0211, Op::Return(Some(2)))?;
    flow.finish(c)?;
    Ok((char_at, add, substring))
}
