//! A second private ContentProvider in the same verified process. Its
//! object handles never alias the strategy cache or the XML parser.
use super::*;
use crate::dex::bootstrap::{FollowKind as Kind, Following};
use alloc::boxed::Box;
use alloc::collections::BTreeSet;
#[path = "provider_counter.rs"]
mod counter;

const RECEIVER: Value = Value::Object(MAX_OBJECTS);
const FIRST: usize = MAX_OBJECTS + 1;

enum Field {
    New(Kind),
    Object,
    Map(BTreeMap<usize, Value>),
    Set(BTreeSet<usize>),
}

impl Field {
    fn ready(&self, kind: Kind) -> bool {
        match (kind, self) {
            (Kind::Object, Self::Object) => true,
            (Kind::Map, Self::Map(map)) => map.is_empty(),
            (Kind::Set, Self::Set(set)) => set.is_empty(),
            _ => false,
        }
    }
    fn init(&mut self, kind: Kind) -> Result<()> {
        if !matches!(self,Self::New(k) if *k==kind) {
            return Err(Bad);
        }
        *self = match kind {
            Kind::Object => Self::Object,
            Kind::Map => Self::Map(BTreeMap::new()),
            Kind::Set => Self::Set(BTreeSet::new()),
        };
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Instance {
    detached: bool,
    constructed: bool,
    // Entries become reachable through the receiver only after iput.
    fields: BTreeMap<u16, Value>,
    objects: Vec<Field>,
    context: Option<(u32, String)>,
    waiting: Option<u16>,
    counter: Option<Box<counter::Progress>>,
    finished: Option<bool>,
}

impl Instance {
    fn validate(&self, link: &Following) -> Result<()> {
        if self.objects.len() != link.members.len() || self.fields.len() != self.objects.len() {
            return Err(Bad);
        }
        for (n, m) in link.members.iter().enumerate() {
            if !self.objects[n].ready(m.kind)
                || self.fields.get(&m.field) != Some(&Value::Object(FIRST + n))
            {
                return Err(Bad);
            }
        }
        Ok(())
    }

    pub(super) fn construct(
        &mut self,
        link: &Following,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        if frame.result.is_some() || self.constructed || self.context.is_some() {
            return Err(Bad);
        }
        if !self.detached {
            let Op::Invoke {
                target: Call::ProviderInit,
                argc: 1,
                args,
            } = op
            else {
                return Err(Bad);
            };
            if frame.get(args[0])? != RECEIVER {
                return Err(Bad);
            }
            self.detached = true;
            return Ok(false);
        }
        let n = self.fields.len();
        if matches!(op, Op::Return(None)) {
            self.validate(link)?;
            self.constructed = true;
            return Ok(true);
        }
        let m = link.members.get(n).ok_or(Bad)?;
        let handle = Value::Object(FIRST + n);
        match op {
            Op::Startup(StartupOp::Allocate { dst, kind })
                if kind == m.ty && self.objects.len() == n =>
            {
                self.objects.push(Field::New(m.kind));
                frame.put(dst, handle);
            }
            Op::Invoke {
                target: Call::Local(id),
                argc: 1,
                args,
            } if id == usize::from(m.constructor) && frame.get(args[0])? == handle => {
                self.objects.get_mut(n).ok_or(Bad)?.init(m.kind)?;
            }
            Op::ProviderField {
                register,
                field,
                store: true,
            } if field == m.field && frame.get(register)? == handle => {
                if !self.objects.get(n).is_some_and(|o| o.ready(m.kind))
                    || self.fields.contains_key(&field)
                {
                    return Err(Bad);
                }
                self.fields.insert(field, handle);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }

    fn bind(&mut self, link: &Following, uid: u32, authority: &str) -> Result<()> {
        if !self.constructed || !self.detached || self.context.is_some() || authority.is_empty() {
            return Err(Bad);
        }
        self.validate(link)?;
        self.context = Some((uid, authority.into()));
        self.detached = false;
        Ok(())
    }

    pub(super) fn callback(
        &mut self,
        link: &Following,
        op: Op,
        frame: &Frame,
        uid: u32,
    ) -> Result<()> {
        let Op::Invoke {
            target: Call::Local(id),
            argc: 0,
            ..
        } = op
        else {
            return Err(Bad);
        };
        if self.detached
            || !self.constructed
            || self.waiting.is_some()
            || self.context.as_ref().map(|c| c.0) != Some(uid)
            || frame.result.is_some()
            || id != usize::from(link.reference)
        {
            return Err(Bad);
        }
        // Suspend this frame for the real static invocation. Only the
        // resolved method may produce the result of the call.
        self.waiting = Some(link.reference);
        Ok(())
    }
}

impl Event<'_> {
    pub(super) fn following_provider(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
    ) -> Result<()> {
        let link = start.following.as_ref().ok_or(Bad)?;
        state.checked_attach(start)?;
        if state.following.is_some() || !self.provider_xml.as_ref().is_some_and(|d| d.finished()) {
            return Err(Bad);
        }
        state.following = Some(Instance::default());
        self.provider_frame(state, start, 10, &[RECEIVER])?;
        // The class declares no attachInfo override. Its inherited method
        // records the installed Context before virtual callback dispatch.
        let context = self.checked_context()?;
        let (_, authority) = context
            .loader
            .providers
            .as_ref()
            .and_then(|p| p.next_details())
            .ok_or(Bad)?;
        let first = state.attachment.as_ref().ok_or(Bad)?;
        if first.uid != context.source.uid || first.authority == authority {
            return Err(Bad);
        }
        state
            .following
            .as_mut()
            .ok_or(Bad)?
            .bind(link, context.source.uid, authority)?;
        self.provider_frame(state, start, 11, &[RECEIVER])
    }
}

impl State {
    pub(in crate::activity::prologue) fn completed(&self) -> usize {
        self.plain.iter().filter(|row| row.completed()).count()
            + usize::from(self.discovery.as_ref().is_some_and(|r| r.completed()))
            + usize::from(self.initialized())
            + usize::from(
                self.following
                    .as_ref()
                    .is_some_and(|r| r.finished.is_some()),
            )
    }

    pub(super) fn report_following(
        &self,
        start: &ProviderStart,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let Some(link) = &start.following else {
            return (self.following.is_none() && self.calls[10..].iter().all(|v| *v == 0))
                .then_some(())
                .ok_or(Bad);
        };
        let receiver = self.following.as_ref().ok_or(Bad)?;
        receiver.validate(link)?;
        let (uid, authority) = receiver.context.as_ref().ok_or(Bad)?;
        if receiver.detached
            || !receiver.constructed
            || !matches!((receiver.finished,receiver.waiting),(None,Some(id)) if id==link.reference)
                && !matches!((receiver.finished, receiver.waiting), (Some(_), None))
            || self.calls[10..12].contains(&0)
            || self.attachment.as_ref().ok_or(Bad)?.uid != *uid
        {
            return Err(Bad);
        }
        writeln!(out,"APK prologue provider next={}/{} init={} calls={} steps={} fields={} uid={} authority={} inherited_attach=true",
            link.file,link.ty,link.init,self.calls[10],self.steps[10],receiver.fields.len(),uid,authority.escape_default()).map_err(|_|Bad)?;
        if link.counter.is_some() {
            self.report_counter(link, out)?;
            return self.report_plain(start, out);
        }
        writeln!(out,"APK prologue provider onCreate={} calls={} steps={} waiting={}/{} target=1/{} {}->{}()I before class initialization",
            link.create,self.calls[11],self.steps[11],link.file,link.reference,link.target,link.class.escape_default(),link.name.escape_default()).map_err(|_|Bad)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(target: Call, count: u8, reg: u8) -> Op {
        Op::Invoke {
            target,
            argc: count,
            args: [reg, 0, 0, 0, 0],
        }
    }
    fn frame(receiver: Value) -> Frame {
        Frame::from_methods(
            &[Some(crate::dex::Method {
                registers: 2,
                params: 1,
                pairs: 0,
                guard: None,
                ops: vec![],
            })],
            0,
            &[receiver],
        )
        .unwrap()
    }
    fn begin(link: &Following) -> (Instance, Frame) {
        let mut state = Instance::default();
        let mut f = frame(RECEIVER);
        let init = call(Call::ProviderInit, 1, 1);
        assert!(
            state
                .construct(link, init, &mut frame(Value::Provider))
                .is_err()
        );
        assert_eq!(state.construct(link, init, &mut f), Ok(false));
        assert!(state.construct(link, init, &mut f).is_err());
        (state, f)
    }
    #[test]
    fn provider_initialization_requires_independent_initialized_members_and_one_receiver() {
        let link = Following::fixture();
        let (mut state, mut f) = begin(&link);
        for (i, m) in link.members.iter().enumerate() {
            assert!(state.bind(&link, 9, "app.example").is_err());
            assert!(state.construct(&link, Op::Return(None), &mut f).is_err());
            let alloc = Op::Startup(StartupOp::Allocate { dst: 0, kind: m.ty });
            let initialize = call(Call::Local(usize::from(m.constructor)), 1, 0);
            let store = Op::ProviderField {
                register: 0,
                field: m.field,
                store: true,
            };
            assert_eq!(state.construct(&link, alloc, &mut f), Ok(false));
            assert_eq!(f.get(0), Ok(Value::Object(FIRST + i)));
            assert!(state.construct(&link, alloc, &mut f).is_err());
            assert!(state.construct(&link, store, &mut f).is_err());
            assert!(
                state
                    .construct(&link, call(Call::Local(0), 1, 0), &mut f)
                    .is_err()
            );
            assert_eq!(state.construct(&link, initialize, &mut f), Ok(false));
            assert!(state.construct(&link, initialize, &mut f).is_err());
            for wrong in [Value::Object(i), RECEIVER, Value::Object(FIRST + i + 1)] {
                f.put(0, wrong);
                assert!(state.construct(&link, store, &mut f).is_err());
            }
            f.put(0, Value::Object(FIRST + i));
            assert_eq!(state.construct(&link, store, &mut f), Ok(false));
            assert!(state.construct(&link, store, &mut f).is_err());
        }
        assert_eq!(state.construct(&link, Op::Return(None), &mut f), Ok(true));
        assert!(state.construct(&link, Op::Return(None), &mut f).is_err());
        let get = call(Call::Local(usize::from(link.reference)), 0, 0);
        assert!(state.callback(&link, get, &f, 9).is_err());
        state.bind(&link, 9, "app.example").unwrap();
        assert!(state.bind(&link, 9, "app.example").is_err());
        assert!(state.callback(&link, get, &f, 10).is_err());
        let local = call(Call::Local(usize::from(link.target)), 0, 0);
        assert!(state.callback(&link, local, &f, 9).is_err());
        assert!(state.callback(&link, Op::Return(Some(0)), &f, 9).is_err());
        state.callback(&link, get, &f, 9).unwrap();
        assert!(state.callback(&link, get, &f, 9).is_err());
        assert!(f.result.is_none());
        assert_eq!(state.waiting, Some(link.reference));
        assert!(Instance::default().fields.is_empty());
    }
}
