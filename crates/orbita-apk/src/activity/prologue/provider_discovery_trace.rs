//! Access is limited to the same provider's manifest entry. A Class token
//! and a package name are not an authorization to read arbitrary metadata.
use super::*;
use crate::dex::ClassId;

const OWNER: ClassId = ClassId::Defined(2);
pub(super) const APP_TAG: i64 = 1 << 12;
pub(super) const CHILD_LABEL: Value = Value::Object(usize::MAX - 81);
const LABEL: Value = Value::Object(usize::MAX - 20);
const COMPONENT: Value = Value::Object(usize::MAX - 21);
const INFO: Value = Value::Object(usize::MAX - 22);
pub(super) const BUNDLE: Value = Value::Object(usize::MAX - 23);

#[path = "provider_discovery_close.rs"]
mod close;
use close::{Closing, Interval};
struct Section {
    name: String,
    started: usize,
}

#[derive(Default)]
pub(super) struct Lookup {
    tag: Option<(u16, String)>,
    section: Option<Section>,
    children: Vec<Section>,
    closed: Vec<Interval>,
    closing: Closing,
    startup_end: Option<usize>,
    returned: bool,
    pending: Option<String>,
    reading: bool,
    label: bool,
    pub(super) level: Option<i32>,
    component: bool,
    identity: Option<(String, String)>,
    pub(super) data: Option<BTreeMap<String, String>>,
    opened: bool,
}

impl Lookup {
    pub(super) fn finished(&self) -> bool {
        self.returned
            && self.startup_end.is_some()
            && self.closing == Closing::Idle
            && self.children.is_empty()
            && !self.reading
            && self.pending.is_none()
    }
    pub(super) fn ended(&self) -> Result<usize> {
        if !self.finished() {
            return Err(Bad);
        }
        self.startup_end.ok_or(Bad)
    }
    // The provider contract collects APP sections in this event only.
    // The same tag governs direct sections and reflective queries.
    pub(super) fn enabled(&self, tag: i64) -> bool {
        let mask = if self.tag.is_some() && matches!(self.level, Some(18..)) {
            APP_TAG
        } else {
            0
        };
        mask & tag != 0
    }
    pub(super) fn request_child(&mut self, name: &str) -> Result<()> {
        if self.pending.is_some()
            || self.startup_end.is_some()
            || self.closing != Closing::Idle
            || self.children.len() >= MAX_ACTIVE
            || self.section.is_none()
            || name.is_empty()
            || name.encode_utf16().count() > 127
            || !self.enabled(APP_TAG)
        {
            return Err(Bad);
        }
        self.pending = Some(name.into());
        Ok(())
    }
    pub(super) fn child(&self, depth: usize) -> Option<(&str, usize)> {
        self.children
            .get(depth)
            .map(|s| (s.name.as_str(), s.started))
    }
    fn next_label(&self) -> Value {
        if self.pending.is_some() {
            CHILD_LABEL
        } else {
            LABEL
        }
    }
    fn begin(&mut self, label: Value, name: &str, step: usize) -> Result<()> {
        if self.startup_end.is_some() {
            return Err(Bad);
        }
        if label == CHILD_LABEL {
            if !self.enabled(APP_TAG)
                || self.children.len() >= MAX_ACTIVE
                || self.section.is_none()
                || self
                    .children
                    .last()
                    .is_some_and(|last| last.started >= step)
            {
                return Err(Bad);
            }
            self.children.push(Section {
                name: self.pending.take().ok_or(Bad)?,
                started: step,
            });
            return Ok(());
        }
        if !self.label
            || label != LABEL
            || self.tag.is_none()
            || self.section.is_some()
            || !matches!(self.level, Some(18..))
            || name.encode_utf16().count() > 127
        {
            return Err(Bad);
        }
        self.section = Some(Section {
            name: name.into(),
            started: step,
        });
        Ok(())
    }
    fn component_name(&mut self, args: [Value; 3], package: &str, name: &str) -> Result<()> {
        if !self.component
            || self.identity.is_some()
            || args != [COMPONENT, Value::PackageName, Value::ClassName(OWNER)]
        {
            return Err(Bad);
        }
        self.identity = Some((package.into(), name.into()));
        Ok(())
    }
    fn request(&self, args: [Value; 3]) -> Result<(&str, &str, i32)> {
        let [Value::PackageManager, COMPONENT, Value::Int(flags)] = args else {
            return Err(Bad);
        };
        if flags != 0x80 || self.data.is_some() {
            return Err(Bad);
        }
        let (package, name) = self.identity.as_ref().ok_or(Bad)?;
        Ok((package, name, flags))
    }
}

fn triple(frame: &Frame, args: [u8; 5]) -> Result<[Value; 3]> {
    Ok([
        frame.get(args[0])?,
        frame.get(args[1])?,
        frame.get(args[2])?,
    ])
}

impl Event<'_> {
    pub(super) fn lookup_service(
        &mut self,
        state: &mut State,
        start: &ProviderStart,
        slot: usize,
        op: Op,
        frame: &mut Frame,
    ) -> Result<bool> {
        let link = start.discovery.as_ref().ok_or(Bad)?;
        let trace = link.trace.as_ref().ok_or(Bad)?;
        let sites = &trace.lookup;
        let r = state.discovery.as_mut().ok_or(Bad)?;
        if !r.looked_up
            || !r.helper.connected(link)?
            || (slot == 5 && !r.bundle.finished && !r.helper.bound(link)?)
        {
            return Err(Bad);
        }
        let lookup = &mut r.trace;
        match (slot, op) {
            (5, Op::Label(dst, 0)) if !lookup.label => {
                lookup.label = true;
                frame.put(dst, LABEL);
            }
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(sites.begin)
                && frame.get(args[0])? == LABEL
                && lookup.label
                && lookup.tag.is_none() =>
            {
                lookup.tag = Some(trace.begin.tag.clone());
                self.provider_frame(state, start, link.slot + 6, &[LABEL])?;
            }
            (
                6,
                Op::Startup(StartupOp::ReadStatic {
                    dst,
                    field,
                    opcode: 0x60,
                }),
            ) if field == trace.begin.sdk
                && !lookup.reading
                && (lookup.level.is_none() || lookup.pending.is_some()) =>
            {
                let value = self
                    .early
                    .as_mut()
                    .ok_or(Bad)?
                    .sdk_level(self.plan.early.as_ref().ok_or(Bad)?)?;
                let Value::Int(level) = value else {
                    return Err(Bad);
                };
                if lookup.level.is_some_and(|old| old != level) {
                    return Err(Bad);
                }
                lookup.reading = true;
                lookup.level = Some(level);
                frame.put(dst, value);
            }
            (
                6,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(trace.begin.api)
                && frame.get(args[0])? == lookup.next_label()
                && lookup.reading
                && matches!(lookup.level, Some(18..))
                && (lookup.section.is_none() || lookup.pending.is_some()) =>
            {
                let label = lookup.next_label();
                self.provider_frame(state, start, link.slot + 7, &[label])?;
            }
            (
                7,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(trace.begin.service) => {
                let step = self.capacity.checked_sub(self.fuel).ok_or(Bad)?;
                lookup.begin(frame.get(args[0])?, &sites.section, step)?;
            }
            (7, Op::Return(None))
                if lookup.section.is_some() && lookup.pending.is_none() && lookup.reading =>
            {
                return Ok(true);
            }
            (6, Op::Return(None))
                if lookup.reading
                    && lookup.pending.is_none()
                    && lookup
                        .level
                        .is_some_and(|level| (level >= 18) == lookup.section.is_some()) =>
            {
                lookup.reading = false;
                return Ok(true);
            }
            (5, Op::Startup(StartupOp::Allocate { dst, kind }))
                if kind == sites.component
                    && !lookup.component
                    && lookup
                        .level
                        .is_some_and(|level| (level >= 18) == lookup.section.is_some()) =>
            {
                lookup.component = true;
                frame.put(dst, COMPONENT);
            }
            (
                5,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == link.context_field && frame.get(receiver)? == HELPER => {
                frame.put(dst, r.helper.read(field)?);
            }
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(sites.package_name)
                && frame.get(args[0])? == Value::Application =>
            {
                self.checked_context()?;
                frame.result = Some(Value::PackageName);
            }
            (5, Op::Class(dst, OWNER)) => frame.put(dst, Value::Class(OWNER)),
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(sites.class_name)
                && frame.get(args[0])? == Value::Class(OWNER) =>
            {
                frame.result = Some(Value::ClassName(OWNER));
            }
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                },
            ) if id == usize::from(sites.construct) => {
                let context = self.checked_context()?;
                let (name, _, _) = context
                    .loader
                    .providers
                    .as_ref()
                    .and_then(|p| p.discovery_details(link.index))
                    .ok_or(Bad)?;
                lookup.component_name(triple(frame, args)?, context.package, name)?;
            }
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 1,
                    args,
                },
            ) if id == usize::from(sites.manager) && frame.get(args[0])? == Value::Application => {
                self.checked_context()?;
                frame.result = Some(Value::PackageManager);
            }
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 3,
                    args,
                },
            ) if id == usize::from(sites.info) => {
                let (package, name, flags) = lookup.request(triple(frame, args)?)?;
                let catalog = self
                    .checked_context()?
                    .loader
                    .providers
                    .as_ref()
                    .ok_or(Bad)?;
                let metadata =
                    catalog.installed_metadata(self.plan, link.index, package, name, flags)?;
                if metadata.len() != r.metadata {
                    return Err(Bad);
                }
                lookup.data = Some(metadata.clone());
                frame.result = Some(INFO);
            }
            (
                5,
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }),
            ) if field == sites.metadata
                && frame.get(receiver)? == INFO
                && lookup.data.is_some()
                && !lookup.opened =>
            {
                lookup.opened = true;
                frame.put(dst, BUNDLE);
            }
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 2,
                    args,
                },
            ) if id == usize::from(sites.target)
                && frame.get(args[0])? == HELPER
                && frame.get(args[1])? == BUNDLE
                && lookup.opened =>
            {
                if let Some(b) = &trace.bundle {
                    let metadata = lookup.data.as_ref().ok_or(Bad)?;
                    if !metadata.keys().eq(b.classes.iter().map(|c| &c.name)) {
                        return Err(Bad);
                    }
                    r.bundle
                        .open(&mut self.capacity, &mut self.fuel, metadata.len())?;
                    self.provider_frame(state, start, link.slot + 8, &[HELPER, BUNDLE])?;
                    let r = state.discovery.as_ref().ok_or(Bad)?;
                    if r.waiting.is_none() {
                        return r.bundle.finished.then_some(false).ok_or(Bad);
                    }
                } else {
                    r.waiting = Some(sites.target);
                }
                return Ok(true);
            }
            (
                5,
                Op::Invoke {
                    target: Call::Local(id),
                    argc: 0,
                    ..
                },
            ) if id == usize::from(sites.end) && r.bundle.finished => {
                lookup.request_finish(&sites.section)?;
                let slot = trace
                    .begin
                    .closing
                    .as_ref()
                    .and_then(|c| c.slot)
                    .ok_or(Bad)?;
                self.provider_frame(state, start, link.slot + slot, &[])?;
            }
            (5, Op::Return(None))
                if r.bundle.finished
                    && lookup.startup_end.is_some()
                    && lookup.closing == Closing::Idle
                    && !lookup.returned =>
            {
                lookup.returned = true;
                return Ok(true);
            }
            (5, Op::Result(dst)) => {
                let value = frame.result.take().ok_or(Bad)?;
                frame.put(dst, value);
            }
            _ => return Err(Error::Framework),
        }
        Ok(false)
    }
}

impl Runtime {
    pub(super) fn report_lookup(
        &self,
        link: &Discovery,
        out: &mut dyn core::fmt::Write,
    ) -> Result<()> {
        let Some(trace) = &link.trace else {
            return self.calls[5..]
                .iter()
                .all(|&c| c == 0)
                .then_some(())
                .ok_or(Bad);
        };
        let active = &self.trace;
        let level = active.level.ok_or(Bad)?;
        if self.calls[5..7].contains(&0)
            || active.reading
            || active.pending.is_some()
            || !active.opened
            || active.data.as_ref().map(BTreeMap::len) != Some(self.metadata)
        {
            return Err(Bad);
        }
        if let Some(section) = &active.section {
            if section.name != trace.lookup.section || self.calls[7] == 0 || level < 18 {
                return Err(Bad);
            }
            let ending = if active.finished() {
                "end"
            } else {
                "end_pending"
            };
            writeln!(out,"APK prologue provider trace={} calls={} steps={} sdk={} bridge={} calls={} steps={} section={} started_step={} {ending}={}",
                trace.lookup.begin,self.calls[6],self.steps[6],level,trace.begin.api,self.calls[7],self.steps[7],section.name.escape_default(),section.started,trace.lookup.end).map_err(|_|Bad)?;
        } else if level >= 18 || self.calls[7] != 0 {
            return Err(Bad);
        }
        let action = if active.finished() {
            "returned"
        } else if trace.bundle.is_some() {
            "invoking"
        } else {
            "waiting"
        };
        writeln!(out,"APK prologue provider lookup={} calls={} steps={} getProviderInfo={} flags=128 field={} entries={} {action}={}/{} {}(Landroid/os/Bundle;)V",
            link.start,self.calls[5],self.steps[5],trace.lookup.info,trace.lookup.metadata,self.metadata,link.file,trace.lookup.target,trace.lookup.name.escape_default()).map_err(|_|Bad)?;
        self.report_bundle(link, out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_metadata_names_require_current_class_package_and_flags() {
        let mut lookup = Lookup::default();
        let mut values = [COMPONENT, Value::PackageName, Value::ClassName(OWNER)];
        assert!(lookup.component_name(values, "app", "app.Owner").is_err());
        lookup.component = true;
        values[2] = Value::ClassName(ClassId::Defined(1));
        assert!(lookup.component_name(values, "app", "app.Owner").is_err());
        values[2] = Value::ClassName(OWNER);
        lookup.component_name(values, "app", "app.Owner").unwrap();
        assert!(lookup.component_name(values, "other", "app.Owner").is_err());
        let args = [Value::PackageManager, COMPONENT, Value::Int(0x80)];
        assert_eq!(lookup.request(args), Ok(("app", "app.Owner", 0x80)));
        assert!(
            lookup
                .request([Value::PackageManager, INFO, Value::Int(0x80)])
                .is_err()
        );
        assert!(
            lookup
                .request([Value::PackageManager, COMPONENT, Value::Int(0x81)])
                .is_err()
        );
        lookup.data = Some(BTreeMap::new());
        assert!(lookup.request(args).is_err());
    }
    #[test]
    fn provider_initialization_trace_records_the_actual_label_and_instruction_position() {
        let mut lookup = Lookup {
            label: true,
            tag: Some((3, "example".into())),
            level: Some(17),
            ..Lookup::default()
        };
        assert!(lookup.begin(LABEL, "example", 5).is_err());
        lookup.level = Some(18);
        assert!(lookup.begin(COMPONENT, "example", 5).is_err());
        assert!(lookup.begin(LABEL, &"a".repeat(128), 5).is_err());
        lookup.begin(LABEL, "example", 9).unwrap();
        assert!(lookup.begin(LABEL, "other", 10).is_err());
        let trace = lookup.section.unwrap();
        assert_eq!((trace.name.as_str(), trace.started), ("example", 9));
    }
}

#[cfg(test)]
#[test]
fn provider_initialization_trace_query_uses_the_event_tag_and_nested_section() {
    let mut t = Lookup::default();
    assert!(!t.enabled(APP_TAG));
    t.level = Some(19);
    t.tag = Some((1, String::from("Trace")));
    t.label = true;
    assert!(t.enabled(APP_TAG));
    assert!(!t.enabled(0) && !t.enabled(APP_TAG >> 1));
    assert!(t.request_child("app").is_err());
    t.begin(LABEL, "outer", 41).unwrap();
    assert!(t.begin(CHILD_LABEL, "unused", 42).is_err());
    t.request_child("Example").unwrap();
    assert!(t.request_child("other").is_err());
    t.begin(CHILD_LABEL, "unused", 43).unwrap();
    assert_eq!(t.child(0), Some(("Example", 43)));
    for depth in 1..MAX_ACTIVE {
        t.request_child("Child").unwrap();
        assert!(t.begin(CHILD_LABEL, "Startup", 43).is_err());
        t.begin(CHILD_LABEL, "Startup", depth + 43).unwrap();
        assert_eq!(t.child(depth), Some(("Child", depth + 43)));
        assert_eq!(t.child(0), Some(("Example", 43)));
    }
    assert!(t.request_child("Overflow").is_err());
    assert!(t.child(MAX_ACTIVE).is_none());
    assert_eq!(t.section.as_ref().unwrap().started, 41);
    assert!(!Lookup::default().enabled(APP_TAG));
}
