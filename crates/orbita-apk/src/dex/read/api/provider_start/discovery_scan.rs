//! Resolve the two inherited map endpoints and Map.Entry.getValue
//! against the same declarations and fields as the signed insertion.
use super::*;

pub(crate) struct Draft {
    methods: [Method; 3],
    sites: [u16; 3],
    declared: [u16; 3],
}
pub(crate) struct Scan {
    pub slot: usize,
    pub allowance: usize,
    pub sites: [u16; 3],
    pub declared: [u16; 3],
    pub boxed: u16,
}

fn getter(d: &File<'_>, owner: &DexClass, m: &DexMethod, field: u16) -> Result<Method> {
    if m.direct || !matches!(m.access, 1 | 0x11) {
        return Err(Bad);
    }
    let mut c = Cursor::straight(d, owner, m, 1, 0, 3)?;
    reg(c.this, 1)?;
    read(&mut c, 0x54, 0, 1, field)?;
    returned(&mut c, 0)?;
    c.finish(1)
}

impl Draft {
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        map: &DexClass,
        base: &DexClass,
        entry: &DexClass,
        fields: [u16; 3],
        sites: [u16; 3],
    ) -> Result<Self> {
        let endpoint = |s: &mut Symbols<'_, '_>, n: usize| -> Result<(Method, u16)> {
            let reference = sites[n];
            let (name, sig) = s.signature(s.methods.at(reference as usize)?)?;
            if body::owner(s, reference)? != map.descriptor
                || sig.descriptor != "()Ljava/util/Map$Entry;"
                || !valid_identifier(&name)
                || map.method(&name, &sig.descriptor).is_some()
            {
                return Err(Bad);
            }
            let m = base.method(&name, &sig.descriptor).ok_or(Bad)?;
            Ok((getter(s.d, base, m, fields[n])?, m.id))
        };
        let (first, a) = endpoint(s, 0)?;
        let (last, b) = endpoint(s, 1)?;
        let signature = "()Ljava/lang/Object;";
        import(s, sites[2], ENTRY_INTERFACE, "getValue", signature)?;
        let value = entry.method("getValue", signature).ok_or(Bad)?;
        if a == b || fields[0] == fields[1] {
            return Err(Bad);
        }
        Ok(Self {
            methods: [first, last, getter(s.d, entry, value, fields[2])?],
            sites,
            declared: [a, b, value.id],
        })
    }

    pub(in crate::dex::read::api::directory::bootstrap) fn install(
        self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        sync: usize,
        boxed: u16,
    ) -> Option<Scan> {
        if slot + 3 > Discovery::MAX_METHODS || sync + 3 > slot {
            return None;
        }
        let first = start.methods.len().checked_sub(slot)?.checked_add(sync)?;
        let mut allowance = self.methods[2].ops.len();
        for (i, m) in self.methods.iter().enumerate() {
            allowance += m.ops.len() + start.methods.get(first + i)?.as_ref()?.ops.len();
            edges.trace(slot + i, &m.ops, None).ok()?;
        }
        start.methods.extend(self.methods.into_iter().map(Some));
        Some(Scan {
            slot,
            allowance,
            sites: self.sites,
            declared: self.declared,
            boxed,
        })
    }
}
