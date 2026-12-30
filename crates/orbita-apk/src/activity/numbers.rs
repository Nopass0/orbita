//! Application scalars and checked Handler IDs live for one process. Initializers run
//! before construction. A checked onCreate may record its clock samples.
//! Nested Activities share the completed values and cannot mutate them.
//! Relaunching creates an independent set of cells.
use super::*;
use crate::dex::{ApplicationNumber as Kind, Component};

#[derive(Clone, Default)]
pub(super) struct Values(Option<Arc<Cells>>);

mod clock;
mod handler;
mod settings;

#[derive(Clone)]
struct Cells {
    settings: settings::Settings,
    clock: clock::Phase,
    next_handler_store: Option<usize>,
    last_handler: u32,
    owner: Arc<()>,
    next: usize,
    previous: usize,
    published: bool,
    values: Vec<i64>,
}

impl Values {
    pub(super) fn new(p: &Program, parent: Option<&Self>) -> Result<Self> {
        let Some(owner) = p.application.as_ref().and_then(|a| a.number_owner.as_ref()) else {
            if parent.is_some_and(|fields| fields.0.is_some()) {
                return Err(Bad);
            }
            return Ok(Self::default());
        };
        if let Some(parent) = parent {
            let app = p.application.as_ref().ok_or(Bad)?;
            let cells = parent.0.as_ref().ok_or(Bad)?;
            if !cells.published
                || matches!(cells.settings, settings::Settings::Running { .. })
                || !Arc::ptr_eq(&cells.owner, owner)
                || cells.next != app.initializers.len()
            {
                return Err(Bad);
            }
            return Ok(parent.clone());
        }
        Ok(Self(Some(Arc::new(Cells {
            owner: Arc::clone(owner),
            settings: Default::default(),
            next: 0,
            previous: 0,
            clock: clock::Phase::Inactive,
            next_handler_store: None,
            last_handler: 0,
            published: false,
            values: vec![0; p.fields.len()],
        }))))
    }

    // A nested Activity can inherit these values only after the entire
    // Application launch succeeded, including construction and callbacks.
    pub(super) fn publish(&mut self, p: &Program) -> Result<()> {
        let Some(cells) = &mut self.0 else {
            return Ok(());
        };
        let cells = Arc::get_mut(cells).ok_or(Bad)?;
        let app = p.application.as_ref().ok_or(Bad)?;
        if cells.published
            || matches!(cells.settings, settings::Settings::Running { .. })
            || cells.next != app.initializers.len()
            || cells.previous != 0
            || !Arc::ptr_eq(&cells.owner, app.number_owner.as_ref().ok_or(Bad)?)
        {
            return Err(Bad);
        }
        let expected = if app.clock_stores.is_empty() {
            clock::Phase::Inactive
        } else {
            clock::Phase::Waiting(app.clock_stores.len())
        };
        if cells.clock != expected
            || cells.next_handler_store.unwrap_or(0) != app.handler_stores.len()
        {
            return Err(Bad);
        }
        cells.clock = clock::Phase::Inactive;
        cells.published = true;
        Ok(())
    }

    pub(super) fn first(&self, p: &Program) -> Result<Option<usize>> {
        let Some(app) = &p.application else {
            return Ok(None);
        };
        if app.number_owner.is_some() {
            let cells = self.0.as_ref().ok_or(Bad)?;
            if !Arc::ptr_eq(&cells.owner, app.number_owner.as_ref().ok_or(Bad)?)
                || cells.published
                || cells.next != 0
                || cells.previous != 0
            {
                return Err(Bad);
            }
        }
        Ok(app.initializers.first().copied())
    }

    fn startup_owner(&mut self, p: &Program) -> Result<&mut Cells> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let cells = self.0.as_mut().and_then(Arc::get_mut).ok_or(Bad)?;
        if cells.published
            || cells.next != app.initializers.len()
            || cells.previous != 0
            || matches!(cells.settings, settings::Settings::Running { .. })
            || !Arc::ptr_eq(&cells.owner, app.number_owner.as_ref().ok_or(Bad)?)
        {
            return Err(Bad);
        }
        Ok(cells)
    }

    // Only the next verified store or return may resume a static frame.
    // No store can be repeated or skipped by changing the continuation.
    fn writing(&mut self, p: &Program, frame: &Frame) -> Result<&mut Cells> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let cells = self.0.as_mut().and_then(Arc::get_mut).ok_or(Bad)?;
        if !Arc::ptr_eq(&cells.owner, app.number_owner.as_ref().ok_or(Bad)?)
            || cells.published
            || app.initializers.get(cells.next) != Some(&frame.method)
            || frame.member.is_some()
            || frame.component.is_some_and(|c| c != Component::Application)
        {
            return Err(Bad);
        }
        let ops = &p
            .methods
            .get(frame.method)
            .and_then(Option::as_ref)
            .ok_or(Bad)?
            .ops;
        if !ops
            .get(cells.previous..frame.ip.checked_sub(1).ok_or(Bad)?)
            .ok_or(Bad)?
            .iter()
            .all(|op| matches!(op, Op::Const(..) | Op::Long(crate::dex::Long::Const(..))))
        {
            return Err(Bad);
        }
        Ok(cells)
    }

    pub(super) fn finish(&mut self, p: &Program, frame: &mut Frame) -> Result<()> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let method = p
            .methods
            .get(frame.method)
            .and_then(Option::as_ref)
            .ok_or(Bad)?;
        if frame.ip != method.ops.len() || !matches!(method.ops.last(), Some(Op::Return(None))) {
            return Err(Bad);
        }
        let cells = self.writing(p, frame)?;
        let mut next = if let Some(&id) = app.initializers.get(cells.next + 1) {
            Frame::new(p, id, &[])?
        } else {
            Frame::new(p, app.init, &[Value::Application])?
        };
        next.component = frame.component;
        cells.next += 1;
        cells.previous = 0;
        *frame = next;
        Ok(())
    }

    pub(super) fn access(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        field: u16,
        register: u8,
        store: bool,
    ) -> Result<()> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let slot = usize::from(field);
        let Some(Field::ApplicationNumber(kind, _)) = p.fields.get(slot) else {
            return Err(Bad);
        };
        let site = p
            .methods
            .get(frame.method)
            .and_then(Option::as_ref)
            .and_then(|m| m.ops.get(frame.ip.checked_sub(1)?))
            .ok_or(Bad)?;
        if !matches!(*site, Op::ApplicationNumber {field:f, register:r, store:s}
            if f == field && r == register && s == store)
        {
            return Err(Bad);
        }
        if store {
            if *kind == Kind::Long
                && self
                    .0
                    .as_ref()
                    .is_some_and(|c| c.clock != clock::Phase::Inactive)
            {
                return self.write_clock(p, frame, slot, register);
            }
            let cells = self.writing(p, frame)?;
            let value = match kind {
                Kind::Long => frame.long(register)?,
                Kind::Int => i64::from(frame.get(register)?.int()?),
                Kind::Boolean => match frame.get(register)? {
                    Value::Int(n @ (0 | 1)) => i64::from(n),
                    _ => return Err(Bad),
                },
            };
            *cells.values.get_mut(slot).ok_or(Bad)? = value;
            cells.previous = frame.ip;
        } else {
            let cells = self.0.as_ref().ok_or(Bad)?;
            if !Arc::ptr_eq(&cells.owner, app.number_owner.as_ref().ok_or(Bad)?)
                || cells.next != app.initializers.len()
            {
                return Err(Bad);
            }
            let value = *cells.values.get(slot).ok_or(Bad)?;
            if *kind == Kind::Long {
                frame.put_long(register, value)?;
            } else {
                frame.put(register, Value::Int(i32::try_from(value).map_err(|_| Bad)?));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    const APK: &[u8] = include_bytes!("../../tests/notebook/Notebook.apk");

    #[test]
    fn notebook_starts_once_per_process_and_shares_values_only_with_its_children() {
        let package = Package::inspect(APK.to_vec()).unwrap();
        package.installable().unwrap();
        let mut app = package.launch().unwrap();
        let first = app.state.numbers.0.clone().unwrap();
        assert_eq!(first.next, 2);
        assert_eq!(app.views()[0].text, "Private notebook");
        for _ in 0..2 {
            app.click(1).unwrap();
            assert_eq!(app.views()[0].text, "Page limit");
            assert_eq!(app.views()[1].text, "42");
            assert!(Arc::ptr_eq(&first, app.state.numbers.0.as_ref().unwrap()));
            app.click(2).unwrap();
            assert_eq!(app.views()[0].text, "Private notebook");
            assert!(Arc::ptr_eq(&first, app.state.numbers.0.as_ref().unwrap()));
        }
        assert!(app.state.numbers.first(&app.program).is_err());
        let next = Package::inspect(APK.to_vec()).unwrap().launch().unwrap();
        assert_eq!(next.views()[0].text, "Private notebook");
        assert!(!Arc::ptr_eq(&first, next.state.numbers.0.as_ref().unwrap()));
        assert!(Values::new(&next.program, Some(&app.state.numbers)).is_err());
    }

    #[test]
    fn notebook_factory_preserves_the_caller_and_never_publishes_partial_stores() {
        let package = Package::inspect(APK.to_vec()).unwrap();
        let p = package.program.as_ref().unwrap();
        let app = p.application.as_ref().unwrap();
        let [parent, child] = app.initializers[..] else {
            panic!()
        };
        let site = |id: usize, op: usize| {
            let Op::ApplicationNumber {
                register: 0,
                field,
                store: true,
            } = p.methods[id].as_ref().unwrap().ops[op]
            else {
                panic!()
            };
            field
        };
        let mut cells = Values::new(p, None).unwrap();
        let mut f = Frame::new(p, parent, &[]).unwrap();
        assert_eq!(cells.first(p).unwrap(), Some(parent));
        let int = site(parent, 1);
        let long = site(parent, 3);
        let boolean = site(child, 1);
        f.ip = 2;
        f.put(0, Value::Int(42));
        f.component = Some(Component::Provider);
        assert!(cells.access(p, &mut f, int, 0, true).is_err());
        f.component = Some(Component::Application);
        assert!(cells.access(p, &mut f, int, 1, true).is_err());
        assert!(cells.access(p, &mut f, boolean, 0, true).is_err());
        cells.access(p, &mut f, int, 0, true).unwrap();
        assert!(cells.access(p, &mut f, int, 0, true).is_err());
        assert!(cells.first(p).is_err());
        assert!(Values::new(p, Some(&cells)).is_err());
        f.ip = 5;
        assert!(cells.finish(p, &mut f).is_err());
        f.ip = 4;
        assert!(cells.access(p, &mut f, long, 0, true).is_err());
        f.put_long(0, -1).unwrap();
        cells.access(p, &mut f, long, 0, true).unwrap();
        f.ip = 5;
        cells.finish(p, &mut f).unwrap();
        assert_eq!(f.method, child);
        assert_eq!(f.component, Some(Component::Application));
        assert!(Values::new(p, Some(&cells)).is_err());
        f.ip = 2;
        f.put(0, Value::Int(2));
        assert!(cells.access(p, &mut f, boolean, 0, true).is_err());
        f.put(0, Value::Int(1));
        cells.access(p, &mut f, boolean, 0, true).unwrap();
        f.ip = 3;
        cells.finish(p, &mut f).unwrap();
        assert_eq!(f.method, app.init);
        assert_eq!(f.component, Some(Component::Application));
        assert_eq!(f.ip, 0);
        assert!(Values::new(p, Some(&cells)).is_err());
        cells.publish(p).unwrap();
        assert!(cells.publish(p).is_err());
        Values::new(p, Some(&cells)).unwrap();
        let other =
            Package::inspect(include_bytes!("../../tests/classlinks/ClassLinks.apk").to_vec())
                .unwrap();
        assert!(Values::new(other.program.as_ref().unwrap(), Some(&cells)).is_err());
    }

    #[cfg(feature = "storage")]
    #[test]
    fn notebook_installed_file_reopens_with_fresh_fields() {
        use crate::storage;
        use orbita_fs::{BlockSize, FsCapabilities, MemoryVolume, VolumeId};
        let block_size = BlockSize(4096);
        let mut fs = MemoryVolume::new(
            VolumeId(1),
            block_size,
            1024,
            FsCapabilities {
                block_size,
                features: &[],
            },
        );
        fs.select_desktop_home(1000, [0; 16], false).unwrap();
        let package = Package::inspect(APK.to_vec()).unwrap();
        storage::install(&mut fs, &package).unwrap();
        let open = || {
            let bytes =
                storage::snapshot(&fs, "/home/user/Android/dev.orbita.notebook.apk").unwrap();
            assert_eq!(&bytes[..], APK);
            let current = Package::inspect_snapshot(bytes).unwrap();
            let prefs = storage::preferences(&fs, &current).unwrap();
            current.launch_with(prefs).unwrap()
        };
        let mut a = open();
        a.click(1).unwrap();
        assert_eq!(a.views()[1].text, "42");
        let b = open();
        assert_eq!(b.views()[0].text, "Private notebook");
        assert!(Values::new(&b.program, Some(&a.state.numbers)).is_err());
        assert!(!Arc::ptr_eq(
            a.state.numbers.0.as_ref().unwrap(),
            b.state.numbers.0.as_ref().unwrap()
        ));
    }
}
