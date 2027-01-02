//! Resolve a logging class without running it. Its static values are a
//! DEX encoded array in declaration order. A class with an initializer may
//! overwrite only the checked slots belonging to that same class.
use super::*;

pub(crate) struct Logging {
    pub member: String,
    pub(super) region: (usize, usize),
    pub(super) encoded: (usize, usize),
    pub(super) private: BTreeMap<u16, u16>,
    pub fields: BTreeMap<u16, StaticValue>,
    pub literals: BTreeMap<u16, String>,
    pub flag: u16,
    pub instance: u16,
    pub units: usize,
    edges: early::Edges,
}

impl Logging {
    pub(crate) fn allows(
        &self,
        id: u16,
        entry: usize,
        site: usize,
        cost: usize,
        writes: u64,
    ) -> bool {
        self.edges
            .allows(usize::from(id), entry, site, cost, writes)
    }
}

enum Initial {
    Cell(StaticValue),
    Literal(u16),
}

struct Encoded<'a> {
    file: &'a File<'a>,
    start: usize,
    pos: usize,
    left: usize,
}

impl<'a> Encoded<'a> {
    fn read(file: &'a File<'a>, at: usize, fields: usize) -> Result<Self> {
        let mut pos = at;
        let left = if pos != 0 {
            file.data(pos, 1)?;
            file.leb(&mut pos)?
        } else {
            0
        };
        if left > fields {
            return Err(Bad);
        }
        Ok(Self {
            file,
            start: at,
            pos,
            left,
        })
    }

    fn byte(&mut self) -> Result<u8> {
        let value = self.file.at(self.pos, 1)?[0];
        self.pos += 1;
        Ok(value)
    }

    fn next(&mut self, ty: &str) -> Result<Initial> {
        if self.left == 0 {
            return match ty {
                "Z" => Ok(Initial::Cell(StaticValue::Boolean(false))),
                value if value.starts_with('L') => Ok(Initial::Cell(StaticValue::Null)),
                _ => Err(Error::Framework),
            };
        }
        self.left -= 1;
        let tag = self.byte()?;
        match (tag, ty) {
            (0x1f | 0x3f, "Z") => Ok(Initial::Cell(StaticValue::Boolean(tag == 0x3f))),
            (0x1e, value) if value.starts_with('L') => Ok(Initial::Cell(StaticValue::Null)),
            (0x17 | 0x37, STRING) => {
                let low = self.byte()?;
                let high = if tag == 0x37 {
                    let high = self.byte()?;
                    if high == 0 {
                        return Err(Bad);
                    }
                    high
                } else {
                    0
                };
                Ok(Initial::Literal(u16::from_le_bytes([low, high])))
            }
            _ => Err(Error::Framework),
        }
    }
}

impl Cursor<'_, '_> {
    pub(super) fn logging(
        &mut self,
        setup: &Setup,
        blocked: &[(usize, usize)],
        bindings: &[Binding],
    ) -> Result<(Logging, Method)> {
        let target = &setup.log;
        let class = self.classes.get(&target.owner).ok_or(Bad)?;
        let init = class.method("<clinit>", "()V").ok_or(Bad)?;
        let at = init.code_offset.ok_or(Bad)?;
        let units = init.code_units;
        let end = at + 16 + 2 * units;
        let id = usize::from(target.initializer);
        let d = &self.unit.d;
        let registers = d.u16(at)?;
        if !matches!(class.access, 1 | 0x11)
            || class.parent.as_deref() != Some("Ljava/lang/Object;")
            || !class.interfaces.is_empty()
            || init.id != target.initializer
            || !init.direct
            || init.access != 0x10008
            || units != 7
            || d.word(at + 12)? != units
            || !(1..=16).contains(&registers)
            || d.u16(at + 2)? != 0
            || d.u16(at + 4)? != 0
            || d.u16(at + 6)? != 0
            || bindings
                .iter()
                .any(|b| b.id == id || at < b.end && b.offset < end)
            || blocked.iter().any(|&(lo, hi)| at < hi && lo < end)
        {
            return Err(Bad);
        }
        let def = self.index.find(&class.descriptor).ok_or(Bad)?.offset(d)?;
        if d.word(def)? != usize::from(target.owner) {
            return Err(Bad);
        }
        let mut pos = d.data(d.word(def + 24)?, 1)?;
        let count = d.leb(&mut pos)?;
        if !(2..=32).contains(&count)
            || count != class.static_fields
            || d.leb(&mut pos)? != class.instance_fields
        {
            return Err(Bad);
        }
        d.leb(&mut pos)?;
        d.leb(&mut pos)?;
        let mut values = Encoded::read(d, d.word(def + 28)?, count)?;
        let mut fields = BTreeMap::new();
        let mut literals = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut owner = None;
        let mut flags = BTreeSet::new();
        let mut index = 0;
        for i in 0..count {
            index = next_id(d, &mut pos, index, i)?;
            let access = d.leb(&mut pos)?;
            let row = self.fields.at(index)?;
            let ty = self.unit.class(d.u16(row + 2)?)?;
            let name = self.symbols.symbol(d.word(row + 4)?)?;
            if d.u16(row)? != usize::from(target.owner)
                || !valid_identifier(&name)
                || !names.insert(name)
                || !matches!(access, 9 | 10 | 0x1a | 0x4a)
            {
                return Err(Bad);
            }
            let value = values.next(ty)?;
            let id = u16::try_from(index).map_err(|_| Bad)?;
            match value {
                Initial::Literal(key) => {
                    let label = self.symbols.symbol(usize::from(key))?;
                    if access != 0x1a
                        || label.is_empty()
                        || label.len() > 256
                        || label.chars().any(char::is_control)
                    {
                        return Err(Bad);
                    }
                    literals.insert(id, label);
                }
                Initial::Cell(value) => {
                    if ty == "Z" && access == 9 {
                        flags.insert(id);
                    }
                    if ty == class.descriptor && access == 0x4a && owner.replace(id).is_some() {
                        return Err(Bad);
                    }
                    fields.insert(id, value);
                }
            }
        }
        // Static and instance lists each begin with a fresh field delta.
        if class.instance_fields > 64 {
            return Err(Error::Limit);
        }
        let mut private = BTreeMap::new();
        let mut index = 0;
        for i in 0..class.instance_fields {
            index = next_id(d, &mut pos, index, i)?;
            let access = d.leb(&mut pos)?;
            let row = self.fields.at(index)?;
            if d.u16(row)? != usize::from(target.owner) || access & 8 != 0 {
                return Err(Bad);
            }
            if access == 2 {
                let name = self.symbols.symbol(d.word(row + 4)?)?;
                if !valid_identifier(&name) || !names.insert(name) {
                    return Err(Bad);
                }
                private.insert(
                    u16::try_from(index).map_err(|_| Bad)?,
                    d.u16(row + 2)? as u16,
                );
            }
        }
        if values.left != 0
            || (values.start < end && at < values.pos)
            || blocked
                .iter()
                .any(|&(lo, hi)| values.start < hi && lo < values.pos)
            || bindings
                .iter()
                .any(|b| values.start < b.end && b.offset < values.pos)
        {
            return Err(Bad);
        }
        let mut ops = Vec::new();
        let mut written = [0u16; 2];
        for (i, opcode) in [0x6au8, 0x69].into_iter().enumerate() {
            let p = at + 16 + i * 6;
            let literal = d.u16(p)?;
            let src = ((literal >> 8) & 15) as u8;
            let n = (literal >> 12) as i32;
            let field = d.u16(p + 4)? as u16;
            if literal & 255 != 0x12
                || usize::from(src) >= registers
                || d.u16(p + 2)? != usize::from(u16::from_le_bytes([opcode, src]))
                || match opcode {
                    0x6a => n > 1 || !flags.contains(&field),
                    0x69 => n != 0 || Some(field) != owner,
                    _ => true,
                }
            {
                return Err(Bad);
            }
            ops.push(Op::Const(src, n));
            ops.push(Op::Startup(StartupOp::Store { src, field, opcode }));
            written[i] = field;
        }
        if d.u16(end - 2)? != 0x000e {
            return Err(Bad);
        }
        ops.push(Op::Return(None));
        let mut edges = early::Edges::default();
        edges.trace(id, &ops, None)?;
        let member = class
            .methods
            .iter()
            .find(|m| usize::from(m.id) == target.level)
            .ok_or(Bad)?;
        if !member.direct
            || member.access != 9
            || member.signature != "(Ljava/lang/String;)V"
            || !valid_identifier(&member.name)
            || member.code_offset.is_none()
        {
            return Err(Bad);
        }
        let logger = Logging {
            member: member.name.clone(),
            region: (at, end),
            encoded: (values.start, values.pos),
            private,
            fields,
            literals,
            flag: written[0],
            instance: written[1],
            units,
            edges,
        };
        Ok((
            logger,
            Method {
                registers: registers as u8,
                params: 0,
                pairs: 0,
                ops,
                guard: None,
            },
        ))
    }
}
