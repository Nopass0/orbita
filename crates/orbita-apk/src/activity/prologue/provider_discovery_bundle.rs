//! The native caller owns both loops and all branches. Services keep only
//! event-local objects and resolve names against this signed installation.
use super::*;
use crate::dex::ClassId;
use trace::BUNDLE;

const MARKER: Value = Value::Object(usize::MAX - 24);
pub(super) const VISITING: Value = Value::Object(usize::MAX - 25);
const KEYS: Value = Value::Object(usize::MAX - 26);
const NAMES: Value = Value::Object(usize::MAX - 27);
const CLASSES: Value = Value::Object(usize::MAX - 28);
const TOKEN: ClassId = ClassId::Defined(3);

fn name(index: usize) -> Result<Value> {
    if index >= 16 {
        return Err(Bad);
    }
    Ok(Value::Object(usize::MAX - 32 - 2 * index))
}
fn text(index: usize) -> Result<Value> {
    if index >= 16 {
        return Err(Bad);
    }
    Ok(Value::Object(usize::MAX - 33 - 2 * index))
}
pub(super) fn token(index: usize) -> Result<Value> {
    if index >= 16 {
        return Err(Bad);
    }
    Ok(Value::Class(ClassId::Defined(4 + index as u8)))
}

struct Iter {
    id: Value,
    position: usize,
    size: usize,
}

impl Iter {
    fn has_next(&self, id: Value) -> Result<bool> {
        if id != self.id || self.position > self.size {
            return Err(Bad);
        }
        Ok(self.position < self.size)
    }
    fn next(&mut self, id: Value) -> Result<usize> {
        if !self.has_next(id)? {
            return Err(Bad);
        }
        self.position += 1;
        Ok(self.position - 1)
    }
    fn current(&self, id: Value) -> Result<usize> {
        self.has_next(id)?;
        self.position.checked_sub(1).ok_or(Bad)
    }
}

#[derive(Default)]
pub(super) struct Walk {
    count: usize,
    marker: Option<String>,
    resource: Option<u32>,
    allocated: bool,
    pub(super) visiting: Option<BTreeSet<usize>>,
    keys: bool,
    iter: Option<Iter>,
    // A binding retains the class's immutable static values in its signed
    // definition. Classes with an executable initializer cannot link here.
    initialized: BTreeSet<usize>,
    pub(super) selected: Option<usize>,
    pub(super) finished: bool,
}

impl Walk {
    pub(super) fn open(&mut self, capacity: &mut usize, fuel: &mut usize, n: usize) -> Result<()> {
        if self.count != 0 || !(1..=16).contains(&n) || *capacity > STEPS || *fuel > *capacity {
            return Err(Error::Budget);
        }
        let extra = (32 + n * 32).min(STEPS - *capacity);
        *capacity += extra;
        *fuel += extra;
        self.count = n;
        Ok(())
    }
    fn iterate(&mut self, source: Value, found: usize) -> Result<Value> {
        let (id, size) = match (source, &self.iter) {
            (KEYS, None) if self.keys && found == 0 => (NAMES, self.count),
            (SET, Some(it)) if !it.has_next(NAMES)? && found <= self.count => (CLASSES, found),
            _ => return Err(Bad),
        };
        self.iter = Some(Iter {
            id,
            position: 0,
            size,
        });
        Ok(id)
    }
    fn entry(&self, expected: Value) -> Result<usize> {
        self.iter.as_ref().ok_or(Bad)?.current(expected)
    }
    fn key(&self, value: Value) -> Result<usize> {
        let index = self.entry(NAMES)?;
        if value != name(index)? {
            return Err(Bad);
        }
        Ok(index)
    }
    fn equals(
        &self,
        receiver: Value,
        value: Value,
        metadata: &BTreeMap<String, String>,
    ) -> Result<bool> {
        let index = self.entry(NAMES)?;
        if receiver != MARKER || value != text(index)? {
            return Err(Bad);
        }
        let marker = self.marker.as_ref().ok_or(Bad)?;
        Ok(marker == metadata.values().nth(index).ok_or(Bad)?)
    }
    fn class(&self, value: Value, found: &BTreeSet<usize>) -> Result<usize> {
        let index = *found.iter().nth(self.entry(CLASSES)?).ok_or(Bad)?;
        if token(index)? != value || !self.initialized.contains(&index) {
            return Err(Bad);
        }
        Ok(index)
    }
}

impl Event<'_> {
    pub(super) fn bundle_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let bundle = link
            .trace
            .as_ref()
            .and_then(|t| t.bundle.as_ref())
            .ok_or(Bad)?;
        let sites = &bundle.sites;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        let b = &mut r.bundle;
        let metadata = r.trace.data.as_ref().ok_or(Bad)?;
        if !r.looked_up
            || !r.helper.connected(link)?
            || metadata.len() != b.count
            || b.count != bundle.classes.len()
        {
            return Err(Bad);
        }
        match op {
            Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) if frame.get(receiver)? == HELPER
                && [link.context_field, link.collections[0].2].contains(&field) =>
            {
                frame.put(dst, r.helper.read(field)?);
            }
            Op::Startup(StartupOp::ReadStatic {
                dst,
                field,
                opcode: 0x60,
            }) if field == sites.marker && b.resource.is_none() => {
                b.resource = Some(bundle.resource);
                frame.put(dst, Value::Int(bundle.resource as i32));
            }
            Op::Startup(StartupOp::Allocate { dst, kind })
                if kind == link.collections[0].0 && !b.allocated && b.marker.is_some() =>
            {
                b.allocated = true;
                frame.put(dst, VISITING);
            }
            Op::Result(dst) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            Op::Class(dst, TOKEN) => frame.put(dst, Value::Class(TOKEN)),
            Op::Startup(StartupOp::Cast { object, interface }) if interface == sites.cast_name => {
                b.key(frame.get(object)?)?;
            }
            Op::Startup(StartupOp::Cast { object, interface }) if interface == sites.cast_class => {
                b.class(frame.get(object)?, r.helper.discovered.as_ref().ok_or(Bad)?)?;
            }
            Op::Invoke {
                target: Call::Local(id),
                argc,
                args,
            } => {
                let id = u16::try_from(id).map_err(|_| Bad)?;
                let receiver = frame.get(args[0])?;
                let found = r.helper.discovered.as_mut().ok_or(Bad)?;
                let result = match argc {
                    2 if id == sites.get_string
                        && receiver == Value::Application
                        && b.marker.is_none() =>
                    {
                        let resource = b.resource.ok_or(Bad)?;
                        if frame.get(args[1])? != Value::Int(resource as i32) {
                            return Err(Bad);
                        }
                        let value = self
                            .provider_xml
                            .as_ref()
                            .ok_or(Bad)?
                            .string(self.plan, resource)?;
                        b.marker = Some(value.into());
                        MARKER
                    }
                    1 if id == link.collections[0].1
                        && b.allocated
                        && receiver == VISITING
                        && b.visiting.is_none() =>
                    {
                        b.visiting = Some(BTreeSet::new());
                        return Ok(false);
                    }
                    1 if id == sites.key_set
                        && receiver == BUNDLE
                        && b.visiting.is_some()
                        && !b.keys =>
                    {
                        b.keys = true;
                        KEYS
                    }
                    1 if id == sites.iterator => b.iterate(receiver, found.len())?,
                    1 if id == sites.has_next => {
                        Value::Int(i32::from(b.iter.as_ref().ok_or(Bad)?.has_next(receiver)?))
                    }
                    1 if id == sites.next => {
                        let pos = b.iter.as_mut().ok_or(Bad)?.next(receiver)?;
                        match receiver {
                            NAMES => name(pos)?,
                            CLASSES => token(*found.iter().nth(pos).ok_or(Bad)?)?,
                            _ => return Err(Bad),
                        }
                    }
                    3 if id == sites.get_value
                        && receiver == BUNDLE
                        && frame.get(args[2])? == Value::Int(0) =>
                    {
                        let index = b.key(frame.get(args[1])?)?;
                        if !metadata.contains_key(&bundle.classes.get(index).ok_or(Bad)?.name) {
                            return Err(Bad);
                        }
                        text(index)?
                    }
                    2 if id == sites.equals => Value::Int(i32::from(b.equals(
                        receiver,
                        frame.get(args[1])?,
                        metadata,
                    )?)),
                    1 if id == sites.for_name => {
                        let index = b.key(receiver)?;
                        let candidate = bundle.classes.get(index).ok_or(Bad)?;
                        let (binary, _) = metadata.iter().nth(index).ok_or(Bad)?;
                        let class = self.checked_context()?.loader.lookup(binary)?.ok_or(Bad)?;
                        if binary != &candidate.name
                            || class.file != link.file
                            || class.type_id != candidate.ty
                            || class.descriptor != candidate.descriptor
                            || class.parent != "Ljava/lang/Object;"
                            || class.parent_definition.is_some()
                        {
                            return Err(Bad);
                        }
                        b.initialized.insert(index);
                        token(index)?
                    }
                    2 if id == sites.assignable && receiver == Value::Class(TOKEN) => {
                        let index = b.entry(NAMES)?;
                        if frame.get(args[1])? != token(index)? || !b.initialized.contains(&index) {
                            return Err(Bad);
                        }
                        Value::Int(i32::from(bundle.classes.get(index).ok_or(Bad)?.implements))
                    }
                    2 if id == sites.add && receiver == SET => {
                        let index = b.entry(NAMES)?;
                        if frame.get(args[1])? != token(index)? || !b.initialized.contains(&index) {
                            return Err(Bad);
                        }
                        Value::Int(i32::from(found.insert(index)))
                    }
                    3 if id == sites.target
                        && receiver == HELPER
                        && frame.get(args[2])? == VISITING
                        && b.visiting.is_some() =>
                    {
                        let index = b.class(frame.get(args[1])?, found)?;
                        if b.selected.is_none() {
                            b.selected = Some(index);
                        } else {
                            if !b.visiting.as_ref().is_some_and(BTreeSet::is_empty) {
                                return Err(Bad);
                            }
                            r.probe
                                .revisit(index, r.helper.resolved.as_ref().ok_or(Bad)?)?;
                        }
                        if bundle.initialize.is_some() {
                            self.provider_frame(
                                state,
                                start,
                                link.slot + 9,
                                &[HELPER, token(index)?, VISITING],
                            )?;
                            let r = state.discovery.as_ref().ok_or(Bad)?;
                            if r.waiting.is_none() {
                                r.probe
                                    .walked(index, r.helper.resolved.as_ref().ok_or(Bad)?)?;
                                return Ok(false);
                            }
                        } else {
                            r.waiting = Some(id);
                        }
                        return Ok(true);
                    }
                    _ => return Err(Error::Framework),
                };
                frame.result = Some(result);
            }
            Op::Return(None)
                if !b.finished
                    && !b.iter.as_ref().ok_or(Bad)?.has_next(CLASSES)?
                    && b.visiting.as_ref().is_some_and(BTreeSet::is_empty)
                    && r.waiting.is_none() =>
            {
                r.probe.exhausted(
                    r.helper.discovered.as_ref().ok_or(Bad)?,
                    r.helper.resolved.as_ref().ok_or(Bad)?,
                )?;
                b.finished = true;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_bundle(
        &self,
        link: &Discovery,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let trace = link.trace.as_ref().ok_or(Bad)?;
        let Some(bundle) = &trace.bundle else {
            return (self.calls[8] == 0 && self.helper.bound(link)?)
                .then_some(())
                .ok_or(Bad);
        };
        let b = &self.bundle;
        let found = self.helper.discovered.as_ref().ok_or(Bad)?;
        let first = b.selected.ok_or(Bad)?;
        let class = bundle.classes.get(first).ok_or(Bad)?;
        if self.calls[8] == 0
            || !found.contains(&first)
            || !b.initialized.contains(&first)
            || !b.visiting.as_ref().is_some_and(|v| {
                if bundle
                    .initialize
                    .as_ref()
                    .is_some_and(|i| i.reflect.is_some())
                {
                    self.probe.visiting(first, v)
                } else {
                    v.is_empty()
                }
            })
            || b.resource != Some(bundle.resource)
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider bundle={} calls={} steps={} string={:#010x} key={} value={} keys={} classes={} discovered={} interface={}",
            trace.lookup.target,self.calls[8],self.steps[8],bundle.resource,bundle.key.escape_default(),b.marker.as_ref().ok_or(Bad)?.escape_default(),
            b.count,b.initialized.len(),found.len(),bundle.interface.escape_default()).map_err(|_|Bad)?;
        for &index in &b.initialized {
            let c = bundle.classes.get(index).ok_or(Bad)?;
            writeln!(
                out,
                "APK prologue provider forName={}/{} {} constants={} assignable={} selected={}",
                link.file,
                c.ty,
                c.name.escape_default(),
                c.fields.len(),
                c.implements,
                index == first
            )
            .map_err(|_| Bad)?;
        }
        let action = if b.finished {
            "returned"
        } else if bundle.initialize.is_some() {
            "invoking"
        } else {
            "waiting"
        };
        writeln!(out,"APK prologue provider initializer={}/{} visiting=0 {action}={}/{} {}(Ljava/lang/Class;Ljava/util/Set;)Ljava/lang/Object;",
            link.file,class.ty,link.file,bundle.sites.target,bundle.sites.name.escape_default()).map_err(|_|Bad)?;
        self.report_initialize(link, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_bundle_budget_cannot_reset_prior_charges_or_be_granted_twice() {
        let mut b = Walk::default();
        let (mut capacity, mut fuel) = (STEPS - 10, 11);
        for size in [0, 17, usize::MAX] {
            assert!(b.open(&mut capacity, &mut fuel, size).is_err());
        }
        assert_eq!((capacity, fuel), (STEPS - 10, 11));
        b.open(&mut capacity, &mut fuel, 2).unwrap();
        assert_eq!((capacity, fuel), (STEPS, 21));
        assert!(b.open(&mut capacity, &mut fuel, 2).is_err());
        assert_eq!((capacity, fuel), (STEPS, 21));
    }

    #[test]
    fn provider_initialization_iterators_keep_name_value_and_class_identity_separate() {
        let metadata = BTreeMap::from([
            (String::from("app.A"), String::from("ignore")),
            (String::from("app.B"), String::from("start")),
        ]);
        let mut b = Walk {
            count: 2,
            keys: true,
            marker: Some("start".into()),
            ..Walk::default()
        };
        assert!(b.iterate(SET, 0).is_err());
        assert_eq!(b.iterate(KEYS, 0), Ok(NAMES));
        assert!(b.key(name(0).unwrap()).is_err());
        assert!(b.iter.as_mut().unwrap().next(CLASSES).is_err());
        assert_eq!(b.iter.as_mut().unwrap().next(NAMES), Ok(0));
        assert_eq!(b.key(name(0).unwrap()), Ok(0));
        assert!(b.key(text(0).unwrap()).is_err());
        assert_eq!(b.equals(MARKER, text(0).unwrap(), &metadata), Ok(false));
        assert!(b.equals(MARKER, text(1).unwrap(), &metadata).is_err());
        assert!(b.iterate(SET, 0).is_err());
        assert_eq!(b.iter.as_mut().unwrap().next(NAMES), Ok(1));
        assert_eq!(b.equals(MARKER, text(1).unwrap(), &metadata), Ok(true));
        assert!(b.key(name(0).unwrap()).is_err());
        assert!(b.iter.as_mut().unwrap().next(NAMES).is_err());
        assert!(b.iterate(KEYS, 1).is_err());
        assert_eq!(b.iterate(SET, 1), Ok(CLASSES));
        let found = BTreeSet::from([1]);
        assert_eq!(b.iter.as_mut().unwrap().next(CLASSES), Ok(0));
        assert!(b.class(token(1).unwrap(), &found).is_err());
        b.initialized.insert(1);
        assert_eq!(b.class(token(1).unwrap(), &found), Ok(1));
        assert!(b.class(token(0).unwrap(), &found).is_err());
        assert!(b.class(Value::Class(TOKEN), &found).is_err());
        assert!(b.iterate(SET, 1).is_err());
        assert!(name(16).is_err() && text(16).is_err() && token(16).is_err());
    }
}
