//! Link the static settings holder read from the inherited callback.
//! Resolve only symbols used by this bounded method. The normal DEX
//! compiler and settings type checker must then accept the entire item.
use super::*;
use crate::dex::{
    Target as FrameworkTarget,
    read::{application::owner, settings},
};

pub(super) const VERSION: &str = "Landroid/os/Build$VERSION;";
pub(super) const STORE: &str = "Landroid/content/SharedPreferences;";

pub(crate) struct Preferences {
    pub(super) region: (usize, usize),
    pub units: usize,
    pub open: u16,
    pub query: u16,
    pub open_site: usize,
    pub query_site: usize,
    pub fields: BTreeMap<u16, SettingsField>,
    pub text: BTreeMap<u16, String>,
    edges: early::Edges,
}

impl Preferences {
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

impl Cursor<'_, '_> {
    fn settings_fields(
        &mut self,
        setup: &Setup,
        fields: &mut [Field],
        owners: &mut [usize],
    ) -> Result<BTreeMap<u16, SettingsField>> {
        let d = &self.unit.d;
        let index = usize::from(setup.owner);
        let name = self.unit.class(index)?;
        let at = self.index.find(name).ok_or(Bad)?.offset(d)?;
        let flags = d.word(at + 4)?;
        if d.word(at)? != index
            || !matches!(flags, 1 | 0x11)
            || d.word(at + 28)? != 0
            || name == self.callback
        {
            return Err(Bad);
        }
        let mut pos = d.data(d.word(at + 24)?, 1)?;
        let count = d.leb(&mut pos)?;
        if !(1..=settings::MAX_FIELDS).contains(&count) || d.leb(&mut pos)? != 0 {
            return Err(Bad);
        }
        d.leb(&mut pos)?;
        d.leb(&mut pos)?;
        let mut declared = BTreeMap::new();
        let mut names = BTreeSet::new();
        let mut id = 0;
        for i in 0..count {
            id = next_id(d, &mut pos, id, i)?;
            let access = d.leb(&mut pos)?;
            let row = self.fields.at(id)?;
            let ty = self.unit.class(d.u16(row + 2)?)?;
            let member = self.symbols.symbol(d.word(row + 4)?)?;
            if d.u16(row)? != index || !valid_identifier(&member) || !names.insert(member) {
                return Err(Bad);
            }
            if (ty, access) == ("Ljava/lang/Boolean;", 10) {
                // The private boxed slot remains inaccessible on every path.
                continue;
            }
            fields[id] = settings::field(ty, flags, access)?;
            let Field::Settings(kind, _) = fields[id] else {
                return Err(Bad);
            };
            owners[id] = index;
            declared.insert(id as u16, kind);
        }
        if fields.get(usize::from(setup.flag))
            != Some(&Field::Settings(SettingsField::Boolean, true))
        {
            return Err(Bad);
        }
        // The callback already proved the declaration and access flags.
        // Recheck the link before granting this class read-only access.
        self.field(setup.context, self.callback, CONTEXT, 0x49)?;
        let id = usize::from(setup.context);
        fields[id] = owner::slot(self.callback, CONTEXT, 0x49)?;
        owners[id] = d.u16(self.fields.at(id)?)?;
        Ok(declared)
    }

    pub(super) fn settings(
        &mut self,
        setup: &Setup,
        origin: (usize, usize),
        bindings: &[Binding],
    ) -> Result<(Preferences, Method)> {
        let class = self.classes.get(&setup.owner).ok_or(Bad)?;
        let init = class.method("<clinit>", "()V").ok_or(Bad)?;
        let at = init.code_offset.ok_or(Bad)?;
        let units = init.code_units;
        let d = &self.unit.d;
        if class.parent.as_deref() != Some("Ljava/lang/Object;")
            || !class.interfaces.is_empty()
            || init.id != setup.initializer
            || init.access != 0x10008
            || !init.direct
            || !(1..=settings::MAX_WORDS).contains(&units)
            || d.word(at + 12)? != units
            || d.u16(at + 2)? != 0
            || d.u16(at + 6)? != 0
            || self.fields.count > 32768
        {
            return Err(Bad);
        }
        let end = at + 16 + units * 2;
        let registers = d.u16(at)?;
        let outs = d.u16(at + 4)?;
        if !(1..=MAX_REGISTERS).contains(&registers)
            || outs != 3
            || (at < origin.1 && origin.0 < end)
            || bindings
                .iter()
                .any(|b| at < b.end && b.offset < end || b.id == usize::from(setup.initializer))
        {
            return Err(Bad);
        }
        let words = d.at(at + 16, units * 2)?;
        let code = File(words);
        let mut fields = vec![Field::ClientOwner; self.fields.count];
        let mut owners = vec![usize::MAX; self.fields.count];
        let declared = self.settings_fields(setup, &mut fields, &mut owners)?;
        let mut targets = vec![
            FrameworkTarget {
                call: Call::Initializer,
                argc: 0,
                is_static: false,
                returns: false
            };
            self.unit.methods.len()
        ];
        let mut open = None;
        let mut query = None;
        let mut pc = 0;
        let mut site = 0;
        let mut version = None;
        while pc < units {
            let op = code.u16(2 * pc)? & 255;
            let id = || code.u16(2 * pc + 2);
            pc += match op {
                0x0a | 0x0c | 0x0e | 0x12 | 0x28 => 1,
                0x13 | 0x15 | 0x1a | 0x29 | 0x32..=0x3d | 0x62 | 0x63 | 0x67 | 0x69 | 0x6a => 2,
                0x14 | 0x1b | 0x2a => 3,
                0x60 => {
                    let id = id()?;
                    let row = self.fields.at(id)?;
                    if self.unit.class(d.u16(row)?)? == VERSION {
                        self.imported_field(id as u16, VERSION, "SDK_INT", "I")?;
                        if version.replace(id).is_some_and(|prior| prior != id) {
                            return Err(Bad);
                        }
                        fields[id] = crate::device::field(VERSION, "SDK_INT", "I").ok_or(Bad)?;
                    }
                    2
                }
                0x6e | 0x72 => {
                    let id = id()?;
                    let method = self.unit.methods.get(id).ok_or(Bad)?;
                    let owner = self.unit.class(method.class)?;
                    let (name, proto) = self.symbols.signature(self.symbols.methods.at(id)?)?;
                    let target = FrameworkTarget::framework(owner, false, &name, &proto)?;
                    let location = match (op, owner, target.call) {
                        (0x6e, CONTEXT, Call::Preferences(Access::Open)) => &mut open,
                        (0x72, STORE, Call::Preferences(Access::Flag)) => &mut query,
                        _ => return Err(Error::Framework),
                    };
                    if target.argc != 3
                        || target.is_static
                        || !target.returns
                        || location.replace((id as u16, site)).is_some()
                    {
                        return Err(Bad);
                    }
                    targets[id] = target;
                    3
                }
                _ => return Err(Error::Framework),
            };
            site += 1;
        }
        let (open, open_site) = open.ok_or(Bad)?;
        let (query, query_site) = query.ok_or(Bad)?;
        if pc != units
            || open_site >= query_site
            || [VERSION, STORE, CONTEXT, "Ljava/lang/Object;"]
                .iter()
                .any(|name| self.index.find(name).is_some())
        {
            return Err(Bad);
        }
        let unit = self.unit;
        let (ops, guard) = code::Compiler {
            owner: usize::from(setup.owner),
            application: Some(self.callback),
            listeners: &Default::default(),
            instances: &Default::default(),
            method: usize::from(setup.initializer),
            client: None,
            client_init: None,
            launcher: usize::MAX,
            file_callback: false,
            screens: &Default::default(),
            methods: &unit.methods,
            field_owners: &owners,
            inherited: None,
            words,
            registers: registers as u8,
            outs: outs as u8,
            types: &unit.type_names(),
            targets: &targets,
            fields: &fields,
            strings: &unit.strings,
            returns: false,
            wide_return: false,
            widths: &unit.widths,
        }
        .compile(None)?;
        if guard.is_some() || ops.len() != site {
            return Err(Bad);
        }
        settings::validate(words, &ops, &fields, |id| id == setup.context)?;
        let mut text = BTreeMap::new();
        for op in &ops {
            if let Op::Label(_, id) = *op {
                let s = self.symbols.symbol(usize::from(id))?;
                if s.is_empty() || s.len() > 256 || s.chars().any(char::is_control) {
                    return Err(Bad);
                }
                text.insert(id, s);
            }
        }
        let mut edges = early::Edges::default();
        edges.trace(usize::from(setup.initializer), &ops, None)?;
        let plan = Preferences {
            region: (at, end),
            units,
            open,
            query,
            open_site,
            query_site,
            fields: declared,
            text,
            edges,
        };
        Ok((
            plan,
            Method {
                registers: registers as u8,
                params: 0,
                pairs: 0,
                ops,
                guard,
            },
        ))
    }
}
