//! First use of a settings field suspends that exact sget until the
//! class returns normally. No constructor or helper can start the class.
use super::*;
use crate::dex::SettingsField as Kind;

#[derive(Clone, Default)]
pub(super) enum Settings {
    #[default]
    Cold,
    Running {
        caller: usize,
        ip: usize,
        fields: Vec<Value>,
    },
    Ready(Vec<Value>),
}

impl Values {
    fn owner(&self, p: &Program) -> Result<usize> {
        let app = p.application.as_ref().ok_or(Bad)?;
        let cells = self.0.as_ref().ok_or(Bad)?;
        if !Arc::ptr_eq(&cells.owner, app.number_owner.as_ref().ok_or(Bad)?)
            || cells.next != app.initializers.len()
        {
            return Err(Bad);
        }
        app.settings.ok_or(Bad)
    }

    // Called only from a field service or to complete its outstanding
    // read after the checked, nested <clinit> frame returned.
    pub(in crate::activity) fn settings_field(
        &mut self,
        p: &Program,
        frame: &mut Frame,
    ) -> Result<Option<Frame>> {
        let init = self.owner(p)?;
        let (store, register, field) = site(p, frame)?;
        let index = usize::from(field);
        let Some(&Field::Settings(kind, public)) = p.fields.get(index) else {
            return Err(Bad);
        };
        let cells = self.0.as_mut().ok_or(Bad)?;
        if frame.method != init {
            if store || !public {
                return Err(Bad);
            }
            match &cells.settings {
                Settings::Cold => {
                    let next = Frame::new(p, init, &[])?;
                    // An event has its own transactional candidate. Never
                    // publish its writes into the caller's previous state.
                    Arc::make_mut(cells).settings = Settings::Running {
                        caller: frame.method,
                        ip: frame.ip,
                        fields: vec![Value::Int(0); p.fields.len()],
                    };
                    return Ok(Some(next));
                }
                Settings::Running { .. } => return Err(Bad),
                Settings::Ready(fields) => frame.put(register, *fields.get(index).ok_or(Bad)?),
            }
            return Ok(None);
        }
        let Settings::Running { fields, .. } = &mut Arc::get_mut(cells).ok_or(Bad)?.settings else {
            return Err(Bad);
        };
        let field = fields.get_mut(index).ok_or(Bad)?;
        if store {
            let value = frame.get(register)?;
            match (kind, value) {
                (Kind::Int, Value::Int(_)) | (Kind::Boolean, Value::Int(0 | 1)) => {}
                (Kind::Text, Value::String(index)) if usize::from(index) < p.strings.len() => {}
                _ => return Err(Bad),
            }
            *field = value;
        } else {
            frame.put(register, *field);
        }
        Ok(None)
    }

    pub(in crate::activity) fn settings_context(
        &self,
        p: &Program,
        frame: &mut Frame,
        slots: &contexts::Slots,
        field: u16,
        register: u8,
    ) -> Result<()> {
        if self.owner(p)? != frame.method
            || !matches!(
                self.0.as_ref().map(|cells| &cells.settings),
                Some(Settings::Running { .. })
            )
            || p.fields.get(usize::from(field))
                != Some(&Field::ApplicationSlot(crate::dex::SlotType::Context))
        {
            return Err(Bad);
        }
        frame.put(register, slots.load(field)?);
        Ok(())
    }

    pub(in crate::activity) fn finish_settings(
        &mut self,
        p: &Program,
        stack: &mut Vec<Frame>,
    ) -> Result<()> {
        let init = self.owner(p)?;
        let done = stack.pop().ok_or(Bad)?;
        let caller = stack.last_mut().ok_or(Bad)?;
        if done.method != init
            || done.component.is_some()
            || done.member.is_some()
            || done.ip
                != p.methods
                    .get(init)
                    .and_then(Option::as_ref)
                    .ok_or(Bad)?
                    .ops
                    .len()
        {
            return Err(Bad);
        }
        let settings = &mut self.0.as_mut().and_then(Arc::get_mut).ok_or(Bad)?.settings;
        let Settings::Running {
            caller: id,
            ip,
            fields,
        } = settings
        else {
            return Err(Bad);
        };
        if caller.method != *id || caller.ip != *ip || site(p, caller)?.0 {
            return Err(Bad);
        }
        *settings = Settings::Ready(core::mem::take(fields));
        if self.settings_field(p, caller)?.is_some() {
            return Err(Bad);
        }
        Ok(())
    }
}

fn site(p: &Program, frame: &Frame) -> Result<(bool, u8, u16)> {
    let Some(&Op::SettingsField {
        store,
        register,
        field,
    }) = p
        .methods
        .get(frame.method)
        .and_then(Option::as_ref)
        .and_then(|m| m.ops.get(frame.ip.checked_sub(1)?))
    else {
        return Err(Bad);
    };
    Ok((store, register, field))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    const APK: &[u8] = include_bytes!("../../../tests/readingmode/ReadingMode.apk");

    fn cold(app: &Activity) -> bool {
        matches!(
            app.state.numbers.0.as_ref().unwrap().settings,
            Settings::Cold
        )
    }

    #[test]
    fn settings_first_read_in_a_child_keeps_the_value_after_finish_and_back() {
        let package = Package::inspect(APK.to_vec()).unwrap();
        package.installable().unwrap();
        let mut app = package.launch().unwrap();
        assert_eq!(app.views()[0].text, "Reading mode");
        assert!(cold(&app));
        app.click(2).unwrap();
        assert!(cold(&app));
        app.click(1).unwrap();
        assert_eq!(app.views()[0].text, "Quiet evening");
        assert!(!cold(&app));
        assert!(app.back().unwrap());
        assert!(!cold(&app));
        app.click(3).unwrap();
        assert_eq!(app.views()[0].text, "Day saved");
        app.click(1).unwrap();
        assert_eq!(app.views()[0].text, "Quiet evening");
        app.click(1).unwrap();
        assert!(!cold(&app));
        assert_eq!(app.views()[0].text, "Day saved");
    }

    #[cfg(feature = "storage")]
    #[test]
    fn settings_reopening_the_installed_package_reads_its_own_latest_flag() {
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
        storage::install(&mut fs, &Package::inspect(APK.to_vec()).unwrap()).unwrap();
        let open = |fs: &MemoryVolume| {
            let bytes =
                storage::snapshot(fs, "/home/user/Android/dev.orbita.readingmode.apk").unwrap();
            assert_eq!(&bytes[..], APK);
            let p = Package::inspect_snapshot(bytes).unwrap();
            let prefs = storage::preferences(fs, &p).unwrap();
            p.launch_with(prefs).unwrap()
        };
        let mut a = open(&fs);
        a.click(1).unwrap();
        assert_eq!(a.views()[0].text, "Day reading");
        a.click(1).unwrap();
        a.click(2).unwrap();
        storage::save_preferences(&mut fs, &mut a).unwrap();
        a.click(1).unwrap();
        assert_eq!(a.views()[0].text, "Day reading");
        let mut b = open(&fs);
        assert!(cold(&b));
        assert!(Values::new(&b.program, Some(&a.state.numbers)).is_err());
        b.click(1).unwrap();
        assert_eq!(b.views()[0].text, "Quiet evening");
        b.click(1).unwrap();
        b.click(3).unwrap();
        storage::save_preferences(&mut fs, &mut b).unwrap();
        let mut c = open(&fs);
        c.click(1).unwrap();
        assert_eq!(c.views()[0].text, "Day reading");
    }

    #[test]
    fn settings_type_error_drops_the_partial_child_and_parent_stays_cold() {
        let mut app = Package::inspect(APK.to_vec()).unwrap().launch().unwrap();
        let key = ("display".into(), "night".into());
        let wrong = preferences::Scalar::Integer(3);
        app.state
            .preferences
            .data
            .insert(key.clone(), wrong.clone());
        assert!(app.click(1).is_err());
        assert!(cold(&app));
        assert_eq!(app.depth(), 1);
        assert_eq!(app.views()[0].text, "Reading mode");
        assert_eq!(app.state.preferences.data.get(&key), Some(&wrong));
    }

    #[test]
    fn settings_return_requires_the_original_waiting_read() {
        let mut app = Package::inspect(APK.to_vec()).unwrap().launch().unwrap();
        let p = &app.program;
        let init = p.application.as_ref().unwrap().settings.unwrap();
        let child = p
            .screens
            .iter()
            .find(|(key, _)| **key != p.entry)
            .unwrap()
            .1
            .create;
        let pos = p.methods[child]
            .as_ref()
            .unwrap()
            .ops
            .iter()
            .position(|op| matches!(op, Op::SettingsField { store: false, .. }))
            .unwrap();
        let mut f = Frame::new(p, child, &[Value::This, Value::Int(0)]).unwrap();
        f.ip = pos + 1;
        let values = &mut app.state.numbers;
        let mut entry = values.settings_field(p, &mut f).unwrap().unwrap();
        assert_eq!(entry.method, init);
        assert!(values.settings_field(p, &mut f).is_err());
        assert!(Values::new(p, Some(values)).is_err());
        entry.ip = p.methods[init].as_ref().unwrap().ops.len();
        f.ip += 1;
        assert!(values.finish_settings(p, &mut vec![f, entry]).is_err());
        assert!(Values::new(p, Some(values)).is_err());
    }
}
