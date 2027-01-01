//! Link an integer count method in the primary member and the class
//! whose indexed factory it calls. Both class initializers run in the
//! signed order, with independent slots even for identical local IDs.
use super::*;
#[path = "counter_body.rs"]
mod body;
#[path = "indexed.rs"]
mod indexed;
#[path = "profile.rs"]
mod profile;

pub(crate) struct Layout {
    pub ty: u16,
    pub init: u16,
    pub field: u16,
    pub length: u8,
    pub integers: Vec<(u16, i32)>,
}

pub(crate) struct Counter {
    pub layouts: [Layout; 2],
    pub count: u16,
    pub reference: u16,
    pub class: String,
    pub name: String,
    pub target: u16,
    pub factory: Option<indexed::Factory>,
    pub profile: Option<Box<profile::Profile>>,
    edges: early::Edges,
}

impl Counter {
    pub(crate) fn allows(
        &self,
        index: usize,
        from: usize,
        trap: usize,
        cost: usize,
        changed: u64,
    ) -> bool {
        self.edges.allows(index, from, trap, cost, changed)
    }
}

pub(super) struct Draft {
    plan: Counter,
    methods: [Method; 3],
    factory: Option<Box<indexed::Bodies>>,
    profile: Option<Box<profile::Draft>>,
}

impl FollowDraft {
    pub(crate) fn capture_counter(
        &mut self,
        file: usize,
        primary: &[u8],
        current: &[u8],
        locate: impl Fn(&str, bool) -> Option<usize>,
    ) {
        if self.link.file == file && file > 1 && self.counter.is_none() {
            self.counter = Draft::capture(&self.link, primary, current, locate)
                .ok()
                .map(Box::new);
        }
    }
}

fn definition(d: &File<'_>, ordinal: Option<usize>) -> Result<usize> {
    let index = ordinal.ok_or(Bad)?;
    if index >= d.word(96)? {
        return Err(Bad);
    }
    Ok(d.word(100)? + 32 * index)
}

fn no_initializer(class: &DexClass) -> bool {
    class.interfaces.is_empty()
        && class.static_fields == 0
        && class.methods.iter().all(|m| m.name != "<clinit>")
}

impl Draft {
    fn capture(
        link: &Following,
        primary: &[u8],
        current: &[u8],
        locate: impl Fn(&str, bool) -> Option<usize>,
    ) -> Result<Self> {
        let mut work = 128 * 1024;
        let mut secondary_work = 128 * 1024;
        let first = File(primary);
        let d = File(current);
        let def = definition(&first, locate(&link.class, true))?;
        let mut src = Symbols::checked(&first, &mut work)?;
        let parent = src.parent(def, &link.class)?.ok_or(Bad)?;
        // A parent with executable initialization or static data is a
        // dependency of its own. Never skip it by walking up the chain.
        let base = if parent != OBJECT {
            let base = definition(&first, locate(&parent, true))?;
            let class = local_class(&mut src, 1, base, &parent, OBJECT)?;
            if !no_initializer(&class) {
                return Err(Error::Framework);
            }
            Some((base, class))
        } else {
            None
        };
        let class = local_class(&mut src, 1, def, &link.class, &parent)?;
        let (a, init) = initializer(&mut src, def, &class)?;
        let method = class.method(&link.name, "()I").ok_or(Bad)?;
        let mut c = Cursor::straight(&first, &class, method, 0, 1, 48)?;
        let sites = c.count_loop()?;
        if sites.bound != a.length {
            return Err(Bad);
        }
        let count = c.finish(0)?;
        let owner = sites.instance_owner(&mut src)?;
        let other = definition(&d, locate(&owner, false))?;
        let mut dst = Symbols::checked(&d, &mut secondary_work)?;
        let dependency = local_class(&mut dst, link.file, other, &owner, OBJECT)?;
        let (b, setup) = initializer(&mut dst, other, &dependency)?;
        if b.length < sites.bound {
            return Err(Error::Framework);
        }
        let (name, target) = sites.resolve(&mut src, &class, &dependency)?;
        let methods = [init, count, setup];
        let mut edges = early::Edges::default();
        for (i, body) in methods.iter().enumerate() {
            edges.trace(12 + i, &body.ops, None)?;
        }
        let factory = indexed::Bodies::capture(
            &mut src,
            &class,
            &mut dst,
            &dependency,
            other,
            &b,
            target,
            sites.config,
        )
        .ok()
        .map(Box::new);
        if let Some(methods) = &factory {
            for (i, m) in methods.methods.iter().enumerate() {
                edges.trace(15 + i, &m.ops, (i == 0).then_some(16))?;
            }
        }
        let profile = if let (Some(f), Some((base_def, base))) = (&factory, base) {
            profile::Draft::capture(
                &mut src,
                (def, &class),
                (base_def, &base),
                &a,
                &owner,
                &sites,
                &f.link,
            )
            .ok()
            .map(Box::new)
        } else {
            None
        };
        if let Some(draft) = &profile {
            for (slot, handler) in [(18, Some(16)), (20, None), (21, Some(9))] {
                edges.trace(slot, &draft.methods[slot - 18].ops, handler)?;
            }
        }
        let plan = Counter {
            profile: None,
            factory: None,
            layouts: [a, b],
            count: method.id,
            reference: sites.instance,
            class: owner,
            name,
            target,
            edges,
        };
        Ok(Self {
            plan,
            methods,
            factory,
            profile,
        })
    }

    pub(super) fn finish(
        self,
        start: &mut ProviderStart,
        link: &mut Following,
        lookup: impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) {
        let mut plan = self.plan;
        let Some((file, ty, flags)) = lookup(&plan.class) else {
            return;
        };
        if usize::from(file) != link.file
            || ty != plan.layouts[1].ty
            || !matches!(flags, 1 | 0x11)
            || plan.count != link.target
            || lookup(&link.class).map(|s| (s.0, s.1)) != Some((1, plan.layouts[0].ty))
        {
            return;
        }
        let [init, count, setup] = self.methods;
        start.methods[12] = Some(init);
        start.methods[13] = Some(count);
        start.methods[14] = Some(setup);
        if let Some(f) = self.factory {
            let [get, init, config] = f.methods;
            start.methods[15] = Some(get);
            start.methods[16] = Some(init);
            start.methods[17] = Some(config);
            plan.factory = Some(f.link);
            if let Some(p) = self.profile {
                let [factory, init, base, active] = p.methods;
                start.methods[18] = Some(factory);
                start.methods[19] = Some(init);
                start.methods[20] = Some(base);
                start.methods[21] = Some(active);
                plan.profile = Some(Box::new(p.profile));
            }
        }
        link.counter = Some(Box::new(plan));
    }
}

fn initializer(
    symbols: &mut Symbols<'_, '_>,
    def: usize,
    class: &DexClass,
) -> Result<(Layout, Method)> {
    let d = symbols.d;
    if !class.interfaces.is_empty() || !(1..=32).contains(&class.static_fields) {
        return Err(Error::Framework);
    }
    let init = class.method("<clinit>", "()V").ok_or(Bad)?;
    if !init.direct || init.access != 0x10008 {
        return Err(Bad);
    }
    let mut c = Cursor::straight(d, class, init, 0, 0, 12)?;
    let (length, ty, field) = c.array_init()?;
    let array = alloc::format!("[{}", class.descriptor);
    if symbols.ty(usize::from(ty))? != array {
        return Err(Bad);
    }
    let mut values = d.word(def + 28)?;
    let encoded = if values == 0 {
        0
    } else {
        d.data(values, 1)?;
        d.leb(&mut values)?
    };
    let mut at = d.word(def + 24)?;
    if at == 0 || encoded > class.static_fields || d.leb(&mut at)? != class.static_fields {
        return Err(Bad);
    }
    for _ in 0..3 {
        d.leb(&mut at)?;
    }
    let table = Table::read(d, 80, 8)?;
    let mut key = 0;
    let mut integers = Vec::new();
    let mut names = BTreeSet::new();
    for i in 0..class.static_fields {
        key = next_id(d, &mut at, key, i)?;
        let flags = d.leb(&mut at)?;
        let row = table.at(key)?;
        let kind = symbols.ty(d.u16(row + 2)?)?;
        let name = symbols.symbol(d.word(row + 4)?)?;
        if d.u16(row)? != d.word(def)? || !names.insert(name) {
            return Err(Bad);
        }
        if key == usize::from(field) {
            // The array is a private static volatile reference, initially null.
            if kind != array || flags != 0x4a {
                return Err(Error::Framework);
            }
            if i < encoded {
                if d.at(values, 1)? != [0x1e] {
                    return Err(Bad);
                }
                values += 1;
            }
        } else {
            if kind != "I" || !matches!(flags, 9 | 0x19) {
                return Err(Error::Framework);
            }
            let value = if i < encoded {
                let Cell::Int(v) = early::encoded_value(d, &mut values, "I")? else {
                    return Err(Bad);
                };
                v
            } else {
                0
            };
            integers.push((u16::try_from(key).map_err(|_| Bad)?, value));
        }
    }
    if integers.len() + 1 != class.static_fields {
        return Err(Bad);
    }
    let layout = Layout {
        ty: u16::try_from(d.word(def)?).map_err(|_| Bad)?,
        init: init.id,
        field,
        length,
        integers,
    };
    Ok((layout, c.finish(0)?))
}
