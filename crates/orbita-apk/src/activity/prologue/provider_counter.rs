//! Private class state for the static call made by the next provider.
//! The two owners have independent fields and object arrays. Only the
//! original class initializers can publish these arrays to their fields.
use super::*;

#[path = "provider_indexed.rs"]
mod indexed;
const FIRST_ARRAY: usize = FIRST + 8;

struct Class {
    values: BTreeMap<u16, Value>,
    field: u16,
    handle: Value,
    length: u8,
    elements: Option<Vec<Option<Value>>>,
    ready: bool,
}

impl Class {
    fn new(index: usize, field: u16, length: u8, integers: &[(u16, i32)]) -> Result<Self> {
        if index >= 2 || !(1..=7).contains(&length) || integers.len() >= 32 {
            return Err(Bad);
        }
        let mut values = BTreeMap::new();
        values.insert(field, Value::Int(0));
        for &(id, value) in integers {
            if values.insert(id, Value::Int(value)).is_some() {
                return Err(Bad);
            }
        }
        Ok(Self {
            values,
            field,
            length,
            handle: Value::Object(FIRST_ARRAY + index),
            elements: None,
            ready: false,
        })
    }

    fn array(&self) -> Result<&[Option<Value>]> {
        let slots = self.elements.as_deref().ok_or(Bad)?;
        if self.values.get(&self.field) != Some(&self.handle)
            || slots.len() != usize::from(self.length)
        {
            return Err(Bad);
        }
        Ok(slots)
    }

    fn initialize(&mut self, op: Op, frame: &mut Frame) -> Result<bool> {
        if self.ready || frame.result.is_some() {
            return Err(Bad);
        }
        match op {
            Op::NewArray(dst, src)
                if self.elements.is_none()
                    && frame.get(src)? == Value::Int(i32::from(self.length)) =>
            {
                self.elements = Some(vec![None; usize::from(self.length)]);
                frame.put(dst, self.handle);
            }
            Op::Startup(StartupOp::Store {
                src,
                field,
                opcode: 0x69,
            }) if field == self.field
                && self.elements.is_some()
                && frame.get(src)? == self.handle =>
            {
                let entry = self.values.get_mut(&field).ok_or(Bad)?;
                if *entry != Value::Int(0) {
                    return Err(Bad);
                }
                *entry = self.handle;
            }
            Op::Return(None) => {
                if self.array()?.iter().any(Option::is_some) {
                    return Err(Bad);
                }
                self.ready = true;
                return Ok(true);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

#[derive(Default)]
pub(super) struct Progress {
    classes: [Option<Class>; 2],
    index: Option<usize>,
    factory: indexed::Run,
    profile: indexed::ProfileRun,
}

impl Progress {
    fn ready(&self, owner: usize) -> Result<&Class> {
        let class = self
            .classes
            .get(owner)
            .and_then(Option::as_ref)
            .ok_or(Bad)?;
        if !class.ready {
            return Err(Bad);
        }
        class.array()?;
        Ok(class)
    }
}

impl Event<'_> {
    fn initialize_owner(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        owner: usize,
    ) -> Result<()> {
        let counter = start
            .following
            .as_ref()
            .and_then(|link| link.counter.as_ref())
            .ok_or(Bad)?;
        let layout = counter.layouts.get(owner).ok_or(Bad)?;
        let progress = state.progress()?;
        let slot = progress.classes.get_mut(owner).ok_or(Bad)?;
        if slot.is_some() {
            return Err(Bad);
        }
        *slot = Some(Class::new(
            owner,
            layout.field,
            layout.length,
            &layout.integers,
        )?);
        self.provider_frame(state, start, 12 + 2 * owner, &[])?;
        state.progress()?.ready(owner)?;
        Ok(())
    }

    pub(in crate::activity::prologue::provider) fn enter_counter(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
    ) -> Result<()> {
        let receiver = state.following.as_mut().ok_or(Bad)?;
        let link = start.following.as_ref().ok_or(Bad)?;
        if receiver.waiting != Some(link.reference)
            || receiver.counter.is_some()
            || receiver.context.as_ref().map(|s| s.0) != Some(self.checked_context()?.source.uid)
        {
            return Err(Bad);
        }
        receiver.counter = Some(Box::default());
        self.initialize_owner(state, start, 0)?;
        if link.counter.as_ref().is_some_and(|c| c.profile.is_some()) {
            state.reserve_iterations(&mut self.capacity, &mut self.fuel)?;
        }
        self.provider_frame(state, start, 13, &[])
    }

    fn enter_factory(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        op: Op,
        frame: &Frame,
    ) -> Result<()> {
        let Op::Invoke {
            target: Call::Local(reference),
            argc: 1,
            args,
        } = op
        else {
            return Err(Bad);
        };
        let Value::Int(index) = frame.get(args[0])? else {
            return Err(Bad);
        };
        let index = usize::try_from(index).map_err(|_| Bad)?;
        let counter = start
            .following
            .as_ref()
            .and_then(|link| link.counter.as_ref())
            .ok_or(Bad)?;
        let progress = state.progress()?;
        if reference != usize::from(counter.reference)
            || frame.result.is_some()
            || !progress.accepts_next(index, counter.profile.is_some())
            || progress.ready(0)?.array()?.get(index) != Some(&None)
        {
            return Err(Bad);
        }
        progress.index = Some(index);
        if index == 0 {
            self.initialize_owner(state, start, 1)?;
        }
        if state.progress()?.ready(1)?.array()?.get(index) != Some(&None) {
            return Err(Bad);
        }
        Ok(())
    }
}

impl State {
    fn progress(&mut self) -> Result<&mut Progress> {
        self.following
            .as_mut()
            .and_then(|r| r.counter.as_deref_mut())
            .ok_or(Bad)
    }

    pub(in crate::activity::prologue::provider) fn initialize_counter(
        &mut self,
        start: &ProviderStart,
        index: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let owner = match index {
            12 => 0,
            14 => 1,
            _ => return Err(Bad),
        };
        let layout = &start
            .following
            .as_ref()
            .and_then(|link| link.counter.as_ref())
            .ok_or(Bad)?
            .layouts[owner];
        let progress = self.progress()?;
        if (owner == 1) != progress.index.is_some() {
            return Err(Bad);
        }
        let class = progress.classes[owner].as_mut().ok_or(Bad)?;
        if class.field != layout.field || class.length != layout.length {
            return Err(Bad);
        }
        class.initialize(op, frame)
    }

    pub(super) fn report_counter(&self, link: &Following, out: &mut dyn core::fmt::Write) -> Result<()> {
        let counter = link.counter.as_ref().ok_or(Bad)?;
        let progress = self
            .following
            .as_ref()
            .and_then(|r| r.counter.as_deref())
            .ok_or(Bad)?;
        let index = progress.index.ok_or(Bad)?;
        let [first, second] = &counter.layouts;
        if self.calls[12..15].contains(&0) || counter.count != link.target {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider onCreate={} calls={} steps={} invoking={}/{} target=1/{} {}->{}()I",
            link.create,self.calls[11],self.steps[11],link.file,link.reference,link.target,link.class.escape_default(),link.name.escape_default()).map_err(|_|Bad)?;
        let a = progress.ready(0)?;
        let b = progress.ready(1)?;
        writeln!(out,"APK prologue provider class=1/{} clinit={} calls={} steps={} field={} slots={} integers={}",
            first.ty,first.init,self.calls[12],self.steps[12],a.field,a.array()?.len(),a.values.len()-1).map_err(|_|Bad)?;
        writeln!(out,"APK prologue provider count={} calls={} steps={} invoking=1/{} index={} target={}/{} {}->{}",
            counter.count,self.calls[13],self.steps[13],counter.reference,index,link.file,counter.target,counter.class.escape_default(),counter.name.escape_default()).map_err(|_|Bad)?;
        if counter.factory.is_some() {
            return self.report_index(link, progress, out);
        }
        writeln!(out,"APK prologue provider class={}/{} clinit={} calls={} steps={} field={} slots={} integers={} waiting={}/{}",
            link.file,second.ty,second.init,self.calls[14],self.steps[14],b.field,b.array()?.len(),b.values.len()-1,link.file,counter.target).map_err(|_|Bad)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame() -> Frame {
        Frame::from_methods(
            &[Some(crate::dex::Method {
                registers: 1,
                params: 0,
                pairs: 0,
                guard: None,
                ops: vec![],
            })],
            0,
            &[],
        )
        .unwrap()
    }
    #[test]
    fn provider_initialization_local_static_numbers_do_not_alias_across_files() {
        let mut a = Class::new(0, 3, 4, &[(5, 7)]).unwrap();
        let mut b = Class::new(1, 3, 4, &[(5, -6)]).unwrap();
        let mut frame = frame();
        let alloc = Op::NewArray(0, 0);
        let put = Op::Startup(StartupOp::Store {
            src: 0,
            field: 3,
            opcode: 0x69,
        });
        assert!(Class::new(0, 3, 4, &[(3, 1)]).is_err());
        for size in [0, 8, 255] {
            assert!(Class::new(0, 3, size, &[]).is_err());
        }
        frame.put(0, Value::Int(-1));
        assert!(a.initialize(alloc, &mut frame).is_err());
        for class in [&mut a, &mut b] {
            frame.put(0, Value::Int(4));
            assert_eq!(class.initialize(alloc, &mut frame), Ok(false));
            assert!(class.initialize(alloc, &mut frame).is_err());
            assert!(class.initialize(Op::Return(None), &mut frame).is_err());
        }
        assert_ne!(a.handle, b.handle);
        assert!(a.initialize(put, &mut frame).is_err());
        assert_eq!(b.initialize(put, &mut frame), Ok(false));
        assert!(b.initialize(put, &mut frame).is_err());
        assert_eq!(b.initialize(Op::Return(None), &mut frame), Ok(true));
        assert!(b.initialize(Op::Return(None), &mut frame).is_err());
        assert_eq!(a.values[&3], Value::Int(0));
        assert_eq!(a.values[&5], Value::Int(7));
        assert_eq!(b.values[&5], Value::Int(-6));
        assert!(b.array().unwrap().iter().all(Option::is_none));
        assert!(a.array().is_err());
    }
}
