//! The local path helper iterates a String[] and constructs a new File
//! for every non-null element. Verify its complete bounded loop. Neither
//! the metadata parser nor the framework computes the helper's return.
use super::*;

pub(crate) struct Builder {
    pub id: u16,
    pub ty: u16,
    pub init: u16,
    edges: early::Edges,
}

impl Builder {
    pub(crate) fn allows(&self, from: usize, to: usize, cost: usize, changed: u64) -> bool {
        self.edges
            .allows(usize::from(self.id), from, to, cost, changed)
    }
}

impl Parser {
    pub(in crate::dex::read::api::directory::bootstrap::provider_start) fn link_builder(
        &mut self,
        symbols: &mut Symbols<'_, '_>,
        class: &DexClass,
    ) -> Result<Method> {
        let mut candidates = self.bindings.iter().filter_map(|(&id, api)| match api {
            XmlApi::BuildPath(name) => Some((id, name)),
            _ => None,
        });
        let (key, name) = candidates.next().ok_or(Bad)?;
        if candidates.next().is_some() || self.xml.is_none() {
            return Err(Bad);
        }
        let id = u16::try_from(key).map_err(|_| Bad)?;
        let member = class
            .method(name, "(Ljava/io/File;[Ljava/lang/String;)Ljava/io/File;")
            .ok_or(Bad)?;
        if member.id != id || !member.direct || !matches!(member.access, 0xa | 0x8a) {
            return Err(Bad);
        }
        let mut c = Cursor::straight(symbols.d, class, member, 2, 3, 32)?;
        let (ty, init) = c.builder_loop()?;
        if symbols.ty(ty as usize)? != PATH {
            return Err(Bad);
        }
        import(
            symbols,
            init,
            PATH,
            "<init>",
            "(Ljava/io/File;Ljava/lang/String;)V",
        )?;
        let method = c.finish(2)?;
        let mut edges = early::Edges::default();
        edges.trace(key, &method.ops, None)?;
        self.builder = Some(Builder {
            id,
            ty,
            init,
            edges,
        });
        Ok(method)
    }
}

impl Cursor<'_> {
    fn builder_loop(&mut self) -> Result<(u16, u16)> {
        let base = self.this;
        let array = base + 1;
        let pair = self.take(0x07)?;
        let path = pair & 15;
        if pair >> 4 != base || path >= base {
            return Err(Bad);
        }
        self.ops.push(Op::Move(path, base));
        let pair = self.take(0x21)?;
        let len = pair & 15;
        if pair >> 4 != array || len >= base || len == path {
            return Err(Bad);
        }
        self.ops.push(Op::ArrayLength(len, array));
        let idx = self.local(0x12)?;
        if [path, len].contains(&idx) {
            return Err(Bad);
        }
        self.ops.push(Op::Const(idx, 0));
        let test = self.pc;
        let head = self.ops.len() as u16;
        if self.take(0x35)? != idx | (len << 4) {
            return Err(Bad);
        }
        let target = test
            .checked_add_signed(self.next()? as i16 as isize)
            .ok_or(Bad)?;
        let exit = (self.ops.len(), target);
        self.ops.push(Op::If {
            condition: 3,
            left: idx,
            right: Some(len),
            target: 0,
        });
        let item = self.local(0x46)?;
        if [path, len, idx].contains(&item) || self.next()?.to_le_bytes() != [array, idx] {
            return Err(Bad);
        }
        self.ops.push(Op::GetObject(item, array, idx));
        let null = self.branch(0x38, item)?;
        let fresh = self.local(0x22)?;
        let ty = self.next()?;
        if [path, len, idx, item].contains(&fresh) {
            return Err(Bad);
        }
        self.ops.push(Op::Startup(StartupOp::Allocate {
            dst: fresh,
            kind: ty,
        }));
        let init = self.invoke(0x70, &[fresh, path, item])?;
        if self.take(0x07)? != path | (fresh << 4) {
            return Err(Bad);
        }
        self.ops.push(Op::Move(path, fresh));
        self.target(null)?;
        if self.take(0xd8)? != idx || self.next()?.to_le_bytes() != [idx, 1] {
            return Err(Bad);
        }
        self.ops.push(Op::Literal {
            operation: 0,
            dst: idx,
            left: idx,
            right: 1,
        });
        let at = self.pc;
        let delta = self.take(0x28)? as i8;
        if at.checked_add_signed(delta as isize) != Some(test) {
            return Err(Bad);
        }
        self.ops.push(Op::Goto(head));
        self.target(exit)?;
        if self.take(0x11)? != path || self.pc != self.words.len() {
            return Err(Bad);
        }
        self.ops.push(Op::Return(Some(path)));
        Ok((ty, init))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const LOOP: [u16; 19] = [
        0x5007, 0x6121, 0x0212, 0x1235, 15, 0x0346, 0x0206, 0x0338, 8, 0x0422, 17, 0x3070, 18,
        0x0304, 0x4007, 0x02d8, 0x0102, 0xf228, 0x0011,
    ];
    fn check(words: &[u16]) -> Result<Vec<Op>> {
        let bytes = words
            .iter()
            .copied()
            .map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        let mut c = Cursor {
            words: &bytes,
            pc: 0,
            ops: Vec::new(),
            registers: 7,
            outs: 3,
            this: 5,
        };
        assert!(matches!(c.builder_loop()?, (17, 18)));
        Ok(c.finish(2)?.ops)
    }
    #[test]
    fn provider_parser_builder_requires_distinct_registers_a_single_increment_and_the_original_loop_targets()
     {
        let ops = check(&LOOP).unwrap();
        assert_eq!(ops.len(), 12);
        for (at, v) in [
            (0, 0x6007),
            (1, 0x6021),
            (2, 0x1212),
            (3, 0x2135),
            (4, 14),
            (4, 0xffff),
            (5, 0x0246),
            (6, 0x0106),
            (7, 0x0238),
            (8, 7),
            (9, 0x0022),
            (11, 0x3071),
            (13, 0x0034),
            (14, 0x0407),
            (15, 0x03d8),
            (16, 0x0002),
            (16, 0x0103),
            (17, 0xf328),
            (18, 0x0511),
        ] {
            let mut malformed = LOOP;
            malformed[at] = v;
            assert!(check(&malformed).is_err(), "{at} {v:#06x}");
        }
        for n in 0..LOOP.len() {
            assert!(check(&LOOP[..n]).is_err());
        }
        let mut extra = LOOP.to_vec();
        extra.push(0);
        assert!(check(&extra).is_err());
    }
    #[cfg(any(unix, windows))]
    #[test]
    fn provider_parser_builder_the_index_increment_executes_on_both_cpus() {
        let method = Method {
            registers: 7,
            params: 2,
            pairs: 0,
            guard: None,
            ops: check(&LOOP).unwrap(),
        };
        let traps = vec![
            false, true, false, false, true, false, true, true, false, false, false, true,
        ];
        assert_eq!(crate::native::method_sizes(method, traps), (333, 392));
    }

    #[test]
    fn provider_parser_builder_must_reach_each_constructor_before_moving_its_result() {
        let mut edges = early::Edges::default();
        edges.trace(3, &check(&LOOP).unwrap(), None).unwrap();
        let link = Builder {
            id: 3,
            ty: 17,
            init: 18,
            edges,
        };
        assert!(link.allows(0, 1, 2, 1));
        assert!(link.allows(2, 4, 3, 4));
        assert!(link.allows(5, 6, 2, 0));
        assert!(!link.allows(5, 7, 3, 0));
        assert!(link.allows(7, 7, 1, 0));
        assert!(link.allows(8, 11, 5, 5));
        assert!(!link.allows(8, 11, 4, 5));
        assert!(!link.allows(8, 11, 5, 8));
        assert!(!link.allows(5, 11, 5, 1));
        assert!(link.allows(5, 11, 5, 4));
    }
}
