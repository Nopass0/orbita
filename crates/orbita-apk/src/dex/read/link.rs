//! Link only the allowed Activity declarations and static helper methods.
//! Descriptors are borrowed from already validated DEX tables. No class
//! loading, JNI, reflection, or resolution by name outside this package.
use super::*;
use alloc::collections::BTreeSet;

pub(crate) const SECTIONS: [(usize, usize, usize); 6] = [
    (56, 4, 2048),
    (64, 4, 512),
    (72, 12, 512),
    (80, 8, MAX_FIELDS),
    (88, 8, 512),
    (96, 32, classes::MAX_CLASSES),
];

#[derive(Default)]
pub(super) struct Budget {
    totals: [usize; SECTIONS.len()],
    pub text: usize,
    pub words: usize,
}

impl Budget {
    pub fn charge(&mut self, i: usize, n: usize) -> Result<()> {
        let total = self.totals[i].checked_add(n).ok_or(Error::Limit)?;
        if total > SECTIONS[i].2 {
            return Err(Error::Limit);
        }
        self.totals[i] = total;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Links<'a> {
    classes: BTreeSet<&'a str>,
    pub screens: BTreeMap<&'a str, usize>,
    pub helpers: BTreeMap<(&'a str, &'a str, &'a str), usize>,
    methods: usize,
    types: usize,
}

impl<'a> Links<'a> {
    pub fn declare(&mut self, unit: &'a Tables<'_>, symbols: &classes::Symbols) -> Result<()> {
        let name = |i: usize| unit.strings[unit.types[i]].as_str();
        // The class table and all its referenced indexes were checked by
        // classes::read, including checks for app-local and reserved names.
        for def in unit.d.section(96, 32, classes::MAX_CLASSES)? {
            let id = unit.d.word(def)?;
            if !self.classes.insert(name(id)) {
                return Err(Error::Multidex);
            }
            if symbols.screens.contains_key(&id) {
                if self.screens.len() >= 8 {
                    return Err(Error::Limit);
                }
                self.screens.insert(name(id), self.types + id);
            }
        }
        // Direct calls into another Activity are disallowed even if the
        // referenced method is static. Only a checked Intent may open it.
        for (&index, body) in &symbols.bodies {
            let m = &unit.methods[index];
            if body.access & (8 | 2) != 8 || symbols.screens.contains_key(&m.class) {
                continue;
            }
            let method = unit.strings[m.name].as_str();
            if matches!(method, "<init>" | "<clinit>") {
                continue;
            }
            let proto = unit.protos[m.signature].descriptor.as_str();
            let key = (name(m.class), method, proto);
            if self.helpers.insert(key, self.methods + index).is_some() {
                return Err(Bad);
            }
        }
        self.types += unit.types.len();
        self.methods += unit.methods.len();
        Ok(())
    }
}

/// Index bases for a single checked DEX. Each operand is checked against
/// its own file first, so it cannot alias a slot in a neighboring file.
pub(super) struct Bases {
    pub fields: u16,
    pub strings: u16,
    pub arrays: u8,
}

impl Bases {
    pub fn relocate(&self, ops: &mut [Op]) {
        for op in ops {
            match op {
                Op::Label(_, text) => *text += self.strings,
                Op::Field { field, .. } | Op::ReadListener { field, .. } => *field += self.fields,
                Op::StaticArray(_, slot) => *slot += self.arrays,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_limits_do_not_grow_with_the_number_of_files() {
        let mut budget = Budget::default();
        for (i, (_, _, max)) in SECTIONS.into_iter().enumerate() {
            for _ in 0..4 {
                budget.charge(i, max / 4).unwrap();
            }
            assert_eq!(budget.charge(i, 1), Err(Error::Limit));
        }
    }
}
