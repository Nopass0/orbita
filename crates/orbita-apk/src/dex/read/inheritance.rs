//! Bind the constructor and onCreate of a package-private Activity chain.
//! Parents are ordinary native call targets, never independent screens. No
//! method is looked up at runtime, even when the class table is out of order.
use super::*;
use alloc::collections::BTreeSet;

const MAX_BASES: usize = 4;

#[derive(Default)]
pub(super) struct Lineage {
    // Includes each leaf and its ancestors. The last edge ends at Activity.
    next: BTreeMap<usize, usize>,
    bases: BTreeSet<usize>,
}

impl Lineage {
    pub fn read(
        d: &File<'_>,
        types: &[&str],
        launcher: &str,
        declared: &BTreeSet<String>,
    ) -> Result<Self> {
        let mut edges = BTreeMap::new();
        for at in d.section(96, 32, classes::MAX_CLASSES)? {
            if edges.insert(d.word(at)?, d.word(at + 8)?).is_some() {
                return Err(Bad);
            }
        }
        let mut tree = Self::default();
        for (&owner, &parent) in &edges {
            let name = *types.get(owner).ok_or(Bad)?;
            if (name == launcher || declared.contains(name))
                && !matches!(*types.get(parent).ok_or(Bad)?, ACTIVITY | LIST_ACTIVITY)
            {
                tree.connect(owner, &edges, types, launcher, declared)?;
            }
        }
        Ok(tree)
    }

    fn connect(
        &mut self,
        leaf: usize,
        edges: &BTreeMap<usize, usize>,
        types: &[&str],
        launcher: &str,
        declared: &BTreeSet<String>,
    ) -> Result<()> {
        let mut owner = leaf;
        let mut seen = BTreeSet::new();
        for depth in 0..=MAX_BASES {
            let parent = *edges.get(&owner).ok_or(Error::Framework)?;
            let name = *types.get(parent).ok_or(Bad)?;
            self.next.insert(owner, parent);
            if name == ACTIVITY {
                return Ok(());
            }
            if depth == MAX_BASES
                || name == launcher
                || declared.contains(name)
                || name.starts_with("Landroid/")
                || name.starts_with("Ljava/")
                || !seen.insert(parent)
            {
                return Err(Error::Framework);
            }
            self.bases.insert(parent);
            owner = parent;
        }
        Err(Error::Framework)
    }

    pub fn is_base(&self, id: usize) -> bool {
        self.bases.contains(&id)
    }

    pub fn contains(&self, id: usize) -> bool {
        self.next.contains_key(&id)
    }

    /// Check the original opcode and the decoded receiver before relocation.
    /// No ordinary helper, callback or different screen can call into a base.
    pub fn validate(
        &self,
        unit: &Tables<'_>,
        method_base: usize,
        i: usize,
        code: &[u8],
        registers: usize,
        ops: &[Op],
    ) -> Result<()> {
        if self.next.is_empty() {
            return Ok(());
        }
        let current = &unit.methods[i];
        let name = unit.strings[current.name].as_str();
        let proto = unit.protos[current.signature].descriptor.as_str();
        let role = match (name, proto) {
            ("<init>", "()V") => Some((1, Call::BaseInit)),
            ("onCreate", BUNDLE) => Some((2, Call::BaseCreate)),
            _ if self.is_base(current.class) => return Err(Error::Framework),
            _ => None,
        };
        let parent = self.next.get(&current.class);
        let mut rest = ops;
        if let (Some(&owner), Some((params, framework))) = (parent, role) {
            let Some((Op::Invoke { target, argc, args }, tail)) = ops.split_first() else {
                return Err(Error::Framework);
            };
            let op = *code.first().ok_or(Bad)?;
            let slot = u16::from_le_bytes(code.get(2..4).ok_or(Bad)?.try_into().unwrap()) as usize;
            let callee = unit.methods.get(slot).ok_or(Bad)?;
            let expected = if self.is_base(owner) {
                Call::Local(method_base + slot)
            } else {
                framework
            };
            let receiver = registers.checked_sub(params).ok_or(Bad)?;
            if callee.class != owner
                || current.name != callee.name
                || current.signature != callee.signature
                || *target != expected
                || usize::from(*argc) != params
                || usize::from(args[0]) != receiver
                || (params == 1 && !matches!(op, 0x70 | 0x76))
                || (params == 2
                    && (!matches!(op, 0x6f | 0x75) || usize::from(args[1]) != receiver + 1))
            {
                return Err(Error::Framework);
            }
            // The first instruction cannot be reached again through an
            // otherwise valid backwards branch in either method.
            if tail.iter().any(|op| op.branch_target() == Some(0)) {
                return Err(Error::Framework);
            }
            rest = tail;
        }
        for item in rest {
            if let Op::Invoke { target, .. } = item {
                match *target {
                    Call::Local(id) => {
                        if let Some(method) = id
                            .checked_sub(method_base)
                            .and_then(|n| unit.methods.get(n))
                            && self.is_base(method.class)
                        {
                            return Err(Error::Framework);
                        }
                    }
                    Call::BaseInit | Call::BaseCreate if parent.is_some() => {
                        return Err(Error::Framework);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    const LAUNCHER: &str = "dev.orbita.inherited.StepActivity";
    const PARENT: &str = "dev.orbita.inherited.BaseActivity";

    fn dex() -> Vec<u8> {
        crate::Archive::open(include_bytes!("../../../tests/inherited/Steps.apk"))
            .unwrap()
            .extract("classes.dex", 65_536)
            .unwrap()
            .unwrap()
    }

    fn tables(bytes: &[u8]) -> (Tables<'_>, classes::Symbols) {
        Tables::read(
            bytes,
            LAUNCHER,
            &[],
            "dev.orbita.inherited",
            &mut link::Budget::default(),
        )
        .unwrap()
    }

    // Exercise the standalone DEX reader. Never install a modified APK.
    fn parse(mut bytes: Vec<u8>) -> Result<Program> {
        let hash = Sha1::digest(&bytes[32..]);
        bytes[12..32].copy_from_slice(&hash);
        let adler = adler2::adler32_slice(&bytes[12..]);
        bytes[8..12].copy_from_slice(&adler.to_le_bytes());
        Program::parse(&[bytes], LAUNCHER, &[])
    }

    fn entry(bytes: &[u8], name: &str) -> usize {
        let (unit, syms) = tables(bytes);
        let id = unit
            .methods
            .iter()
            .position(|m| m.class == syms.owner && unit.strings[m.name] == name)
            .unwrap();
        syms.bodies[&id].code + 16
    }

    #[test]
    fn bases_are_never_screens_and_cannot_be_final_or_abstract() {
        let bytes = dex();
        assert!(parse(bytes.clone()).is_ok());
        assert!(matches!(
            Program::parse(
                core::slice::from_ref(&bytes),
                LAUNCHER,
                &[PARENT.to_string()]
            ),
            Err(Error::Framework)
        ));
        let (unit, syms) = tables(&bytes);
        let pos = unit
            .d
            .section(96, 32, 2)
            .unwrap()
            .find(|&at| syms.lineage.is_base(unit.d.word(at).unwrap()))
            .unwrap();
        for flag in [0x10u32, 0x200, 0x400] {
            let mut changed = bytes.clone();
            changed[pos + 4..pos + 8].copy_from_slice(&flag.to_le_bytes());
            assert!(parse(changed).is_err());
        }
        let mut cycle = bytes.clone();
        cycle[pos + 8..pos + 12].copy_from_slice(&(syms.owner as u32).to_le_bytes());
        assert!(matches!(parse(cycle), Err(Error::Framework)));
    }

    #[test]
    fn only_a_direct_constructor_and_a_super_lifecycle_call_on_this_are_accepted() {
        let bytes = dex();
        let init = entry(&bytes, "<init>");
        let create = entry(&bytes, "onCreate");
        assert_eq!((bytes[init], bytes[create]), (0x70, 0x6f));
        for (at, opcode) in [(init, 0x6f), (create, 0x70), (create, 0x6e)] {
            let mut changed = bytes.clone();
            changed[at] = opcode;
            assert!(parse(changed).is_err());
        }
        // Both receiver registers are in range. Swapping them still breaks super.
        let mut changed = bytes.clone();
        changed[create + 4] = changed[create + 4].rotate_left(4);
        assert!(matches!(parse(changed), Err(Error::Framework)));
        let mut changed = bytes.clone();
        changed[create + 4] &= 0xf;
        assert!(matches!(parse(changed), Err(Error::Framework)));
        let mut changed = bytes.clone();
        changed[create + 2..create + 4].copy_from_slice(&bytes[init + 2..init + 4]);
        assert!(parse(changed).is_err());
    }

    #[test]
    fn contiguous_register_ranges_bind_to_the_same_parent() {
        let bytes = dex();
        let init = entry(&bytes, "<init>");
        let create = entry(&bytes, "onCreate");
        let mut ranged = bytes;
        for (at, opcode, count) in [(init, 0x76, 1), (create, 0x75, 2)] {
            ranged[at] = opcode;
            ranged[at + 1] = count;
            ranged[at + 4] &= 0xf;
            ranged[at + 5] = 0;
        }
        assert!(parse(ranged.clone()).is_ok());
        ranged[create + 4] = 0;
        assert!(parse(ranged).is_err());
    }

    #[test]
    fn only_the_first_invoke_can_bind_to_the_exact_immediate_base() {
        let bytes = dex();
        let (unit, syms) = tables(&bytes);
        let pos = entry(&bytes, "onCreate");
        let i = unit
            .methods
            .iter()
            .position(|m| m.class == syms.owner && unit.strings[m.name] == "onCreate")
            .unwrap();
        let other = unit
            .methods
            .iter()
            .position(|m| m.class == syms.owner && unit.strings[m.name] == "onClick")
            .unwrap();
        let slot = unit.d.u16(pos + 2).unwrap();
        let start = 29;
        let call = Op::Invoke {
            target: Call::Local(start + slot),
            argc: 2,
            args: [2, 3, 0, 0, 0],
        };
        let check = |method, code: &[u8], ops: &[Op]| {
            syms.lineage.validate(&unit, start, method, code, 4, ops)
        };
        let code = &bytes[pos..pos + 6];
        assert!(check(i, code, &[call]).is_ok());
        assert!(check(i, code, &[Op::Nop, call]).is_err());
        assert!(check(i, code, &[call, call]).is_err());
        assert!(check(i, code, &[call, Op::Goto(0)]).is_err());
        let again = Op::If {
            condition: 0,
            left: 0,
            right: None,
            target: 0,
        };
        assert!(check(i, code, &[call, again]).is_err());
        let case = Op::Case {
            register: 1,
            key: -1,
            target: 0,
        };
        assert!(check(i, code, &[call, case]).is_err());
        assert!(check(other, code, &[call]).is_err());
        assert!(check(i, &code[..2], &[call]).is_err());
        let bad = Op::Invoke {
            target: Call::Local(start + i),
            argc: 2,
            args: [2, 3, 0, 0, 0],
        };
        assert!(check(i, code, &[bad]).is_err());
    }

    #[test]
    fn bounded_ancestry_is_order_independent_and_requires_an_activity_root() {
        let names = [
            "Lx/Screen;",
            "Lx/A;",
            "Lx/B;",
            "Lx/C;",
            "Lx/D;",
            "Lx/E;",
            ACTIVITY,
            "Ljava/lang/Object;",
        ];
        let connect = |edges: BTreeMap<usize, usize>| {
            let mut tree = Lineage::default();
            tree.connect(0, &edges, &names, names[0], &BTreeSet::new())?;
            Ok::<_, Error>(tree)
        };
        let mut edges = BTreeMap::from([(0, 3), (3, 1), (1, 4), (4, 2), (2, 6)]);
        let tree = connect(edges.clone()).unwrap();
        assert_eq!(tree.bases.len(), 4);
        assert!(!tree.is_base(0) && !tree.is_base(6));
        edges.insert(5, 6);
        for next in [0, 1, 2, 5, 7, 100] {
            edges.insert(2, next);
            assert!(connect(edges.clone()).is_err());
        }
        edges.remove(&2);
        assert!(connect(edges).is_err());
    }
}
