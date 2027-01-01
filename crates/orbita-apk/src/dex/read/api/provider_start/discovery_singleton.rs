//! A synchronized static factory which preserves the selected reference
//! in a local across monitor exit. Verify both copies and its catch-all.
use super::*;

pub(crate) struct Factory {
    methods: Option<[Method; 2]>,
    pub slot: usize,
    pub allowance: usize,
    pub clinit: u16,
    pub owner: u16,
    pub object: u16,
    pub locks: [u16; 2],
    pub instance: u16,
    pub constructor: u16,
    pub signature: String,
    catch: usize,
}

fn shared(s: &mut Symbols<'_, '_>, class: &DexClass, def: usize) -> Result<(u16, [u16; 2])> {
    let d = s.d;
    let mut p = d.word(def + 24)?;
    let mut data = d.word(def + 28)?;
    if p == 0
        || data == 0
        || class.static_fields > MAX_FIELDS
        || class.instance_fields > MAX_FIELDS
        || d.leb(&mut p)? != class.static_fields
        || d.leb(&mut p)? != class.instance_fields
    {
        return Err(Bad);
    }
    d.leb(&mut p)?;
    d.leb(&mut p)?;
    d.data(data, 1)?;
    let encoded = d.leb(&mut data)?;
    if encoded > class.static_fields {
        return Err(Bad);
    }
    let mut field = 0;
    let mut names = BTreeSet::new();
    let table = Table::read(d, 80, 8)?;
    let mut locks = Vec::new();
    let mut instance = None;
    for n in 0..class.static_fields {
        field = next_id(d, &mut p, field, n)?;
        let row = table.at(field)?;
        let flags = d.leb(&mut p)?;
        let name = s.symbol(d.word(row + 4)?)?;
        if d.u16(row)? != d.word(def)? || !valid_identifier(&name) || !names.insert(name) {
            return Err(Bad);
        }
        let id = u16::try_from(field).map_err(|_| Bad)?;
        match (flags, s.ty(d.u16(row + 2)?)?.as_str(), n < encoded) {
            (0x18..=0x1a, "I", true)
                if matches!(early::encoded_value(d, &mut data, "I")?, Cell::Int(_)) => {}
            (0x18..=0x1a, STRING, true) => {
                // Long exception messages in class constants are not names.
                // Keep the normal identifier limit, MUTF-8 checks and shared
                // work budget. No constant is imported as a platform symbol.
                let key = Scope::encoded_string(d, &mut data)? as usize;
                let at = d.word(s.strings.at(key)?)?;
                let text = d.bounded_string(at, 4096)?;
                *s.work = s.work.checked_sub(text.len() + 1).ok_or(Error::Limit)?;
            }
            (0x1a, OBJECT, present) => {
                if present {
                    if d.at(data, 1)? != [0x1e] {
                        return Err(Bad);
                    }
                    data += 1;
                }
                locks.push(id);
            }
            (0x4a, "Z", false) => {}
            (0x4a, ty, false) if ty == class.descriptor && instance.is_none() => {
                instance = Some(id)
            }
            _ => return Err(Bad),
        }
    }
    Ok((instance.ok_or(Bad)?, locks.try_into().map_err(|_| Bad)?))
}

fn copy_to(c: &mut Cursor<'_>, dst: u8, src: u8) -> Result<()> {
    if c.take(7)? != dst | (src << 4) || dst == src {
        return Err(Bad);
    }
    c.ops.push(Op::Move(dst, src));
    Ok(())
}

fn body(
    c: &mut Cursor<'_>,
    instance: u16,
    lock: u16,
    ty: u16,
) -> Result<(u16, usize, usize, usize, usize)> {
    let value = c.read_shared(instance)?;
    let ready = c.branch(0x39, value)?;
    let monitor = c.read_shared(lock)?;
    if value == monitor {
        return Err(Bad);
    }
    c.monitor(monitor, true)?;
    let begin = c.pc;
    let cached = c.read_shared(instance)?;
    if cached == monitor {
        return Err(Bad);
    }
    copy_to(c, value, cached)?;
    let initialized = c.branch(0x39, value)?;
    let (src, kind) = allocation(c)?;
    if src == monitor || kind != ty {
        return Err(Bad);
    }
    let constructor = c.invoke(0x70, &[src, c.this])?;
    copy_to(c, value, src)?;
    c.store_shared(value, instance)?;
    c.target(initialized)?;
    c.monitor(monitor, false)?;
    let jump = c.short_jump()?;
    let cleanup = c.pc;
    let handler = c.ops.len();
    let fault = c.catch_register()?;
    if fault == monitor {
        return Err(Bad);
    }
    c.monitor(monitor, false)?;
    let end = c.pc;
    c.throw(fault)?;
    c.target(jump)?;
    c.target(ready)?;
    if c.take(0x11)? != value {
        return Err(Bad);
    }
    c.ops.push(Op::Return(Some(value)));
    Ok((constructor, begin, end, cleanup, handler))
}

impl Factory {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        class: &DexClass,
        def: usize,
        initialize: &DexMethod,
        object_init: u16,
        base: &Class,
    ) -> Result<Self> {
        let d = s.d;
        let owner = u16::try_from(d.word(def)?).map_err(|_| Bad)?;
        if !class.interfaces.is_empty() {
            return Err(Bad);
        }
        let (instance, mut locks) = shared(s, class, def)?;
        let init = class.method("<clinit>", "()V").ok_or(Bad)?;
        if !init.direct || init.access != 0x10008 {
            return Err(Bad);
        }
        let mut c = Cursor::straight(d, class, init, 0, 1, 15)?;
        // Declaration order need not equal the order of publication.
        let (dst, object, ctor) = c.new_object(s, OBJECT)?;
        if ctor != object_init || c.take(0x69)? != dst {
            return Err(Bad);
        }
        let field = c.next()?;
        if field == locks[1] {
            locks.swap(0, 1);
        }
        if field != locks[0] {
            return Err(Bad);
        }
        c.ops.push(Op::Startup(StartupOp::Store {
            src: dst,
            field,
            opcode: 0x69,
        }));
        let (kind, ctor) = c.shared_lock(s, locks[1])?;
        if kind != object || ctor != object_init {
            return Err(Bad);
        }
        let first = c.finish(0)?;
        let at = initialize.code_offset.ok_or(Bad)?;
        let regs = d.u16(at)?;
        if !(4..=16).contains(&regs)
            || initialize.code_units != 26
            || d.u16(at + 2)? != 1
            || d.u16(at + 4)? != 2
            || d.u16(at + 6)? != 1
            || d.word(at + 12)? != 26
        {
            return Err(Bad);
        }
        let mut c = Cursor {
            words: d.at(at + 16, 52)?.as_chunks::<2>().0,
            pc: 0,
            ops: Vec::new(),
            registers: regs,
            outs: 2,
            this: (regs - 1) as u8,
        };
        let (constructor, begin, end, cleanup, catch) = body(&mut c, instance, locks[0], owner)?;
        let mut pos = try_items(d, at + 68, [(begin, end, 1)])?;
        if d.at(pos, 2)? != [1, 0] {
            return Err(Bad);
        }
        pos += 2;
        if d.leb(&mut pos)? != cleanup {
            return Err(Bad);
        }
        isolated(class, initialize, pos)?;
        let m = declared(class, constructor, &[0x10002])?;
        if m.name != "<init>"
            || !m.direct
            || m.signature != alloc::format!("({})V", base.class.descriptor)
        {
            return Err(Bad);
        }
        Ok(Self {
            methods: Some([first, c.finish(1)?]),
            slot: 0,
            allowance: 0,
            clinit: init.id,
            owner,
            object,
            locks,
            instance,
            constructor,
            signature: m.signature.clone(),
            catch,
        })
    }
    pub(super) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
    ) -> Option<usize> {
        if slot + 2 > Discovery::MAX_METHODS {
            return None;
        }
        let [first, second] = self.methods.take()?;
        edges.trace(slot, &first.ops, None).ok()?;
        edges.trace(slot + 1, &second.ops, Some(self.catch)).ok()?;
        self.allowance = first.ops.len() + second.ops.len();
        self.slot = slot;
        start.methods.extend([Some(first), Some(second)]);
        Some(self.allowance)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_static_messages_do_not_widen_symbol_limits() {
        let mut bytes = vec![0u8; 112];
        bytes[108] = 112;
        bytes.extend([0xda, 0x0b]);
        bytes.resize(114 + 1498, b'a');
        bytes.push(0);
        assert_eq!(File(&bytes).string(112), Err(Error::Limit));
        assert_eq!(File(&bytes).bounded_string(112, 4096).unwrap().len(), 1498);
        bytes[118] = 0;
        assert!(File(&bytes).bounded_string(112, 4096).is_err());
        bytes[112..114].copy_from_slice(&[0x81, 0x20]);
        assert_eq!(File(&bytes).bounded_string(112, 4096), Err(Error::Limit));
    }
    #[test]
    fn provider_initialization_factory_keeps_both_reference_copies_and_unlocks_the_matching_monitor()
     {
        let words = [
            0x62, 7, 0x39, 23, 0x162, 8, 0x11d, 0x262, 7, 0x2007, 0x39, 10, 0x222, 9, 0x2070, 19,
            0x32, 0x2007, 0x69, 7, 0x11e, 0x428, 0x20d, 0x11e, 0x227, 0x11,
        ];
        let check = |words: [u16; 26]| {
            let bytes = words.map(u16::to_le_bytes);
            let mut cursor = Cursor {
                words: &bytes,
                pc: 0,
                ops: Vec::new(),
                registers: 4,
                outs: 2,
                this: 3,
            };
            body(&mut cursor, 7, 8, 9)
        };
        assert_eq!(check(words), Ok((19, 7, 24, 22, 13)));
        for (index, change) in [
            (3, 22),
            (5, 7),
            (6, 0x1d),
            (8, 8),
            (9, 0x1007),
            (11, 11),
            (13, 10),
            (16, 0x23),
            (17, 0x2107),
            (19, 8),
            (20, 0x21e),
            (22, 0x10d),
            (23, 0x21e),
            (24, 0x127),
            (25, 0x211),
        ] {
            let mut altered = words;
            altered[index] = change;
            assert!(check(altered).is_err());
        }
    }
}
