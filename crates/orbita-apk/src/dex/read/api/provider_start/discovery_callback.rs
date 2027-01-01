//! The adapter's listener interface has a separate event switch. Bind
//! the declaration and the captured listener's override for every arm.
use super::*;
#[path = "discovery_forward.rs"]
mod forward;

const INVALID_EVENT: &str = "Ljava/lang/IllegalArgumentException;";

pub(crate) struct Arm {
    pub interface: u16,
    draft: Option<forward::Forward>,
    pub target: u16,
    pub name: String,
    pub signature: String,
}

pub(crate) struct Callback {
    methods: Option<[Method; 2]>,
    pub slot: usize,
    pub allowance: usize,
    pub table: activation::ListenerTable,
    pub owner: String,
    pub branches: Vec<Option<Arm>>,
    pub expected: usize,
    pub forward: Option<forward::Forward>,
    pub target: u16,
}

fn invalid_event(s: &mut Symbols<'_, '_>, c: &mut Cursor<'_>) -> Result<()> {
    let (error, kind) = allocation(c)?;
    if s.ty(usize::from(kind))? != INVALID_EVENT {
        return Err(Bad);
    }
    let dst = c.local(0x1a)?;
    if dst == error {
        return Err(Bad);
    }
    let label = c.next()?;
    validate_message(&s.symbol(label as usize)?)?;
    c.ops.push(Op::Label(dst, label));
    c.public_call(
        s,
        0x70,
        &[error, dst],
        INVALID_EVENT,
        "<init>",
        "(Ljava/lang/String;)V",
    )?;
    c.throw(error)
}

impl Callback {
    pub(crate) fn owns(&self, slot: usize) -> bool {
        (self.slot..self.slot + 2).contains(&slot)
            || self
                .forward
                .as_ref()
                .is_some_and(|f| (f.slot..f.slot + 2).contains(&slot))
    }
    pub(super) fn capture(
        s: &mut Symbols<'_, '_>,
        adapter: &DexClass,
        m: &DexMethod,
        listener: &DexClass,
        w: &wrap::Wrap,
        event: &str,
        notify: u16,
        locate: &impl Fn(&str) -> Option<usize>,
    ) -> Result<Self> {
        let mut c = Cursor::straight(s.d, adapter, m, 3, 3, 96)?;
        reg(c.this, 2)?;
        reg(c.local(0x62)?, 0)?;
        let field = c.next()?;
        let (init, table) = activation::listener_table(s, adapter, field, event, locate)?;
        c.ops.push(Op::Startup(StartupOp::ReadStatic {
            dst: 0,
            field,
            opcode: 0x62,
        }));
        if c.invoke(0x6e, &[4])? != table.ordinal {
            return Err(Bad);
        }
        reg(c.local(0x0a)?, 1)?;
        c.ops.push(Op::Result(1));
        reg(c.local(0x44)?, 0)?;
        if c.next()? != 0x0100 {
            return Err(Bad);
        }
        c.ops.push(Op::GetInt(0, 0, 1));
        let (switch, end, first, count) = activation::packed_keys(&mut c, 0)?;
        if count != 7 {
            return Err(Bad);
        }
        let mut joins = vec![c.short_jump()?];
        let mut labels = vec![(c.pc, u16::try_from(c.ops.len()).map_err(|_| Bad)?)];
        invalid_event(s, &mut c)?;
        let full = s.ty(usize::from(w.full))?;
        let (_, contract) = definition(s, adapter, &full, locate)?;
        if contract.methods.len() != 6 || !matches!(contract.access, 0x600 | 0x601) {
            return Err(Bad);
        }
        let owner = m
            .signature
            .strip_suffix(&alloc::format!("{event})V"))
            .ok_or(Bad)?;
        let parameter = alloc::format!("{owner})V");
        let mut actions: Vec<(usize, Arm)> = Vec::new();
        for i in 0..6 {
            labels.push((c.pc, u16::try_from(c.ops.len()).map_err(|_| Bad)?));
            let offset = c.ops.len();
            read(&mut c, 0x54, 0, 2, w.captures[0])?;
            let interface = c.invoke(0x72, &[0, 3])?;
            let declaration = contract
                .methods
                .iter()
                .find(|item| item.id == interface)
                .ok_or(Bad)?;
            let target = listener
                .method(&declaration.name, &declaration.signature)
                .ok_or(Bad)?;
            if declaration.direct
                || declaration.access != 0x401
                || declaration.signature != parameter
                || !valid_identifier(&declaration.name)
                || target.direct
                || target.code_offset.is_none()
                || !matches!(target.access, 1 | 0x11 | 0x1001 | 0x1011)
                || actions
                    .iter()
                    .any(|(_, a)| a.interface == interface || a.target == target.id)
            {
                return Err(Bad);
            }
            actions.push((
                offset,
                Arm {
                    interface,
                    target: target.id,
                    draft: forward::Forward::capture(s, listener, target, &full, locate).ok(),
                    name: target.name.clone(),
                    signature: target.signature.clone(),
                },
            ));
            if i != 5 {
                joins.push(c.short_jump()?);
            }
        }
        if c.next()? != 0 {
            return Err(Bad);
        }
        c.ops.push(Op::Nop);
        for join in joins {
            c.target(join)?;
        }
        read(&mut c, 0x54, 0, 2, w.captures[1])?;
        let missing = c.branch(0x38, 0)?;
        if c.invoke(0x72, &[0, 3, 4])? != notify {
            return Err(Bad);
        }
        c.target(missing)?;
        done(&mut c)?;
        if c.pc != end {
            return Err(Bad);
        }
        activation::packed_targets(&mut c, switch, first, &labels)?;
        let mut branches = Vec::new();
        for op in &c.ops[first..first + count] {
            let Op::Case { target, .. } = op else {
                return Err(Bad);
            };
            if *target == labels[0].1 {
                branches.push(None);
            } else {
                let idx = actions
                    .iter()
                    .position(|(pos, _)| *pos == usize::from(*target))
                    .ok_or(Bad)?;
                branches.push(Some(actions.swap_remove(idx).1));
            }
        }
        if !actions.is_empty() {
            return Err(Bad);
        }
        Ok(Self {
            methods: Some([c.finish(3)?, init]),
            slot: 0,
            allowance: 0,
            table,
            owner: listener.descriptor.clone(),
            branches,
            expected: 0,
            forward: None,
            target: 0,
        })
    }
    pub(in crate::dex::read::api::directory::bootstrap) fn install(
        &mut self,
        start: &mut ProviderStart,
        slot: usize,
        edges: &mut early::Edges,
        source: &activation::EventLinks,
        active: u16,
        values_slot: usize,
        lookup: &impl Fn(&str) -> Option<(u16, u16, u32)>,
    ) -> Option<()> {
        let table = &self.table;
        if slot + 2 > Discovery::MAX_METHODS
            || lookup(INVALID_EVENT).is_some()
            || values_slot >= slot
            || !lookup(&table.owner).is_some_and(|(file, ty, access)| {
                usize::from(file) == table.file && ty == table.ty && access == 0x1000
            })
            || source.call != table.call
            || source.ordinal != table.ordinal
            || table.reads.len() != source.reads.len()
        {
            return None;
        }
        let mut choice = None;
        for (reference, key, name) in &table.reads {
            let field = source
                .reads
                .iter()
                .find(|a| a.reference == *reference && a.name == *name)?
                .field;
            if field == active {
                if choice.replace(usize::from(*key).checked_sub(1)?).is_some() {
                    return None;
                }
            }
        }
        self.expected = choice?;
        self.target = self.branches.get(self.expected)?.as_ref()?.target;
        let [callback, init] = self.methods.take()?;
        let values = start
            .methods
            .get(
                start
                    .methods
                    .len()
                    .checked_sub(slot)?
                    .checked_add(values_slot)?,
            )?
            .as_ref()?;
        self.allowance = callback.ops.len() + init.ops.len() + values.ops.len();
        edges.trace(slot, &callback.ops, None).ok()?;
        edges.trace(slot + 1, &init.ops, None).ok()?;
        self.slot = slot;
        start.methods.extend([Some(callback), Some(init)]);
        for (i, branch) in self.branches.iter_mut().enumerate() {
            if let Some(mut f) = branch.as_mut().and_then(|arm| arm.draft.take())
                && i == self.expected
                && let Some(extra) = f.install(start, slot + 2, edges, lookup)
            {
                self.allowance += extra;
                self.forward = Some(f);
            }
        }
        Some(())
    }
}
