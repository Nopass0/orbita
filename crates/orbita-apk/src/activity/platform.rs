//! Small app-local Android services. Neither UI events nor DEX objects
//! carry a reference to a system service. No host clipboard is accessible.
use super::*;

pub(super) const ARRAY_COUNT: usize = 32;
const ARGUMENTS: usize = 16;
const OUTPUT_BYTES: usize = 1024;

/// A foreground notification rendered inside the Activity's bounds.
/// Its plain text is untrusted. It has no associated action.
#[derive(Clone)]
pub struct Toast {
    /// Untrusted resource or plain text supplied by the current application.
    pub text: String,
    /// Whether Android's LENGTH_LONG was requested.
    pub long: bool,
    /// Inert foreground colors confined to the message text.
    pub colors: Vec<Foreground>,
}

impl Activity {
    /// Consume the latest message once. The caller chooses when to hide it.
    pub fn take_toast(&mut self) -> Option<Toast> {
        self.state.toast.take()
    }

    /// Dispatch a long press to a checked visible widget. The boolean
    /// result tells the UI whether the listener consumed the normal click.
    pub fn long_click(&mut self, index: usize) -> Result<bool> {
        if self.closed {
            return Err(Bad);
        }
        let view = self.views.get(index).filter(|v| v.long_press).ok_or(Bad)?;
        let mut state = self.state.clone();
        let p = &self.program;
        let frame = Frame::new(
            p,
            state.screen.long_click.ok_or(Bad)?,
            &[Value::This, Value::Object(view.object)],
        )?;
        let mut budget = Budget::new(&state)?;
        let result = state.run(p, frame, &mut budget)?.ok_or(Bad)?.int()?;
        if !matches!(result, 0 | 1) {
            return Err(Bad);
        }
        drop(budget);
        self.publish(state)?;
        Ok(result != 0)
    }
}

impl Budget {
    pub(super) fn array(&mut self, count: i32) -> Result<Value> {
        let count = usize::try_from(count).map_err(|_| Bad)?;
        if self.arrays.len() >= ARRAY_COUNT || count > ARGUMENTS {
            return Err(Error::Budget);
        }
        let index = self.arrays.len() as u8;
        self.arrays.push(vec![Value::Int(0); count]);
        Ok(Value::Array(index))
    }

    fn resource_array(&mut self, p: &Program, id: u32) -> Result<Value> {
        let items = p.resources.string_array(id)?;
        if self.arrays.len() >= ARRAY_COUNT || items.len() > crate::resources::MAX_ARRAY_ITEMS {
            return Err(Error::Budget);
        }
        let key = self.arrays.len() as u8;
        self.arrays
            .push(items.iter().copied().map(Value::Resource).collect());
        Ok(Value::ResourceArray(key))
    }

    pub(super) fn resource_item(&self, key: u8, index: Value) -> Result<Value> {
        let index = usize::try_from(index.int()?).map_err(|_| Bad)?;
        self.arrays
            .get(usize::from(key))
            .and_then(|array| array.get(index))
            .copied()
            .ok_or(Bad)
    }

    pub(super) fn store(&mut self, array: Value, index: i32, value: Value) -> Result<()> {
        let key = match array {
            Value::Array(key)
                if value.matches(Field::String) || matches!(value, Value::Integer(_)) =>
            {
                key
            }
            Value::Projection(key) if value.matches(Field::String) && value != Value::Int(0) => key,
            Value::ResourceArray(key) | Value::StringArray(key) if value.matches(Field::String) => key,
            _ => return Err(Bad),
        };
        let n = usize::try_from(index).map_err(|_| Bad)?;
        *self
            .arrays
            .get_mut(usize::from(key))
            .and_then(|a| a.get_mut(n))
            .ok_or(Bad)? = value;
        Ok(())
    }

    pub(super) fn charge(&mut self, bytes: usize) -> Result<()> {
        self.text_bytes = self.text_bytes.checked_sub(bytes).ok_or(Error::Budget)?;
        Ok(())
    }
}

/// Parse Java's literal, ordered and numbered string/integer placeholders.
/// Widths, flags and arbitrary formatting instructions are not delegated
/// to a language runtime or interpreted as memory references.
fn formatted(
    template: &str,
    args: &[Value],
    render: impl Fn(Value, char) -> Result<String>,
) -> Result<String> {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    let mut implicit = 0;
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
        } else if chars.peek() == Some(&'%') {
            chars.next();
            out.push('%');
        } else {
            let mut which = 0usize;
            while let Some(digit) = chars.peek().and_then(|ch| ch.to_digit(10)) {
                chars.next();
                which = which * 10 + digit as usize;
                if !(1..=ARGUMENTS).contains(&which) {
                    return Err(Bad);
                }
            }
            let index = if which == 0 {
                implicit += 1;
                implicit - 1
            } else if chars.next() == Some('$') {
                which - 1
            } else {
                return Err(Bad);
            };
            let specifier = chars.next().filter(|c| matches!(c, 'd' | 's')).ok_or(Bad)?;
            let text = render(*args.get(index).ok_or(Bad)?, specifier)?;
            out.push_str(&text);
        }
        if out.len() > OUTPUT_BYTES {
            return Err(Error::Budget);
        }
    }
    Ok(out)
}

impl State {
    pub(super) fn platform(
        &mut self,
        p: &Program,
        call: Call,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Call::*;
        use Value::This;
        let value = match (call, args) {
            (FilledArray, cells) => {
                let array = b.array(cells.len() as i32)?;
                for (index, cell) in cells.iter().enumerate() {
                    b.store(array, index as i32, *cell)?;
                }
                array
            }
            (Integer, [Value::Int(i)]) => Value::Integer(*i),
            (IntegerValue, [Value::Integer(i)]) => Value::Int(*i),
            (GetClass, [receiver]) => Value::Class(self.class_of(p, *receiver)?),
            (GetClassLoader, [This]) if self.attached => Value::PackageLoader,
            (GetClassLoader, [Value::Application | Value::BaseContext])
                if self.application_bound =>
            {
                Value::PackageLoader
            }
            (LoadClass, [Value::PackageLoader, key]) => {
                let name = key.string_ref(p, self)?;
                b.charge(name.len())?;
                Value::Class(p.load_class(&name)?)
            }
            (ClassName, [Value::Class(class)]) => {
                let name = class.name(p)?;
                b.charge(name.len())?;
                Value::ClassName(*class)
            }
            (GetApplication, [This]) if !self.attached => Value::Int(0),
            (GetApplication | ApplicationContext, [This]) if self.attached => Value::Application,
            (ApplicationContext, [Value::Application]) => Value::Application,
            (GetPackageName, [This | Value::Application | Value::BaseContext])
                if !p.package_name.is_empty() =>
            {
                Value::PackageName
            }
            (GetResources, [This | Value::Application]) => Value::Resources,
            (ResourceString, [Value::Resources, Value::Int(id)]) => {
                Value::Resource(p.resources.reference(*id as u32)?)
            }
            (ResourceStringArray, [Value::Resources, Value::Int(id)]) => {
                b.resource_array(p, *id as u32)?
            }
            (Resolver, [This | Value::Application]) => Value::Resolver,
            (SecureSetting, [Value::Resolver, key]) => {
                let key = key.string_ref(p, self)?;
                b.charge(key.len())?;
                // No secure settings are published by the isolated profile.
                if key != "android_id" {
                    return Err(Error::Framework);
                }
                Value::Int(0)
            }
            (GetService, [This | Value::Application, key]) => {
                let key = key.string_ref(p, self)?;
                b.charge(key.len())?;
                match key.as_ref() {
                    "clipboard" => Value::Clipboard,
                    "connectivity" => Value::ConnectivityManager,
                    "batterymanager" => Value::BatteryManager,
                    "sensor" => Value::SensorManager,
                    "vibrator" => Value::Haptic(crate::dex::HapticKind::Motor),
                    "vibrator_manager" => Value::Haptic(crate::dex::HapticKind::Manager),
                    "download" => Value::DownloadManager,
                    "notification" => Value::NotificationManager,
                    _ => return Err(Error::Framework),
                }
            }
            (GetClip, [Value::Clipboard]) => {
                // An Activity can read back its own plain-text copy. The system
                // clipboard is never an input, including for a SEND receiver.
                let Some(text) = self.private_clip.clone() else {
                    return Ok(Some(Value::Int(0)));
                };
                if b.clips.len() >= ARRAY_COUNT {
                    return Err(Error::Budget);
                }
                b.charge(text.len())?;
                let value = self.keep_text(&text, &mut b.live)?;
                let slot = b.clips.len() as u8;
                b.clips.push(value);
                Value::Clip(slot)
            }
            (NewClip, [label, text]) => {
                if b.clips.len() >= ARRAY_COUNT {
                    return Err(Error::Budget);
                }
                if *label != Value::Int(0) {
                    label.snapshot(self)?;
                }
                let slot = b.clips.len() as u8;
                b.clips.push(text.snapshot(self)?);
                Value::Clip(slot)
            }
            (CopyText, [Value::Clipboard, v]) | (SetClip, [Value::Clipboard, v]) => {
                let text = match (call, v) {
                    (SetClip, Value::Clip(index)) => {
                        *b.clips.get(usize::from(*index)).ok_or(Bad)?
                    }
                    (CopyText, value) => value.snapshot(self)?,
                    _ => return Err(Bad),
                };
                let text = text.string_ref(p, self)?;
                b.charge(text.len())?;
                self.private_clip = Some(text.into_owned());
                return Ok(None);
            }
            (
                MakeToast | MakeTextToast,
                [
                    This | Value::Application,
                    value,
                    Value::Int(duration @ (0 | 1)),
                ],
            ) => {
                if b.messages.len() >= ARRAY_COUNT {
                    return Err(Error::Budget);
                }
                let mut colors = Vec::new();
                let text = match (call, value) {
                    (MakeToast, Value::Int(id)) => {
                        String::from(p.resources.text(p.resources.reference(*id as u32)?)?)
                    }
                    (MakeTextToast, Value::Styled(index)) => {
                        let text = b.styles.plain(*index)?.string_ref(p, self)?;
                        colors = b.styles.snapshot(*index)?;
                        text.into_owned()
                    }
                    (MakeTextToast, v) if *v != Value::Int(0) => {
                        v.snapshot(self)?.string_ref(p, self)?.into_owned()
                    }
                    _ => return Err(Bad),
                };
                b.charge(text.len())?;
                if !crate::xml::visible(&text, 160) || !input::valid(&text, 128) {
                    return Err(Bad);
                }
                let slot = b.messages.len() as u8;
                b.messages.push(Toast {
                    text,
                    long: *duration == 1,
                    colors,
                });
                Value::Toast(slot)
            }
            (ShowToast, [Value::Toast(id)]) => {
                let message = b.messages.get(usize::from(*id)).ok_or(Bad)?.clone();
                b.charge(message.text.len())?;
                self.toast = Some(message);
                self.toast_count = self.toast_count.saturating_add(1);
                return Ok(None);
            }
            (
                Format,
                [
                    This | Value::Application,
                    Value::Int(id),
                    Value::Array(slot),
                ],
            )
            | (ResourceFormat, [Value::Resources, Value::Int(id), Value::Array(slot)]) => {
                let raw = p.resources.text(p.resources.reference(*id as u32)?)?;
                b.charge(raw.len())?;
                let values = b.arrays.get(usize::from(*slot)).ok_or(Bad)?;
                let result = formatted(raw, values, |value, specifier| match (specifier, value) {
                    (_, Value::Integer(n)) => Ok(n.to_string()),
                    (_, Value::Int(0)) => Ok(String::from("null")),
                    ('s', value) => value.text(p, self),
                    _ => Err(Bad),
                })?;
                b.charge(result.len())?;
                self.keep_text(&result, &mut b.live)?
            }
            // Helper constructors can be present in the DEX. The subset
            // neither constructs helper instances nor executes Object.init.
            _ => return Err(Error::Framework),
        };
        Ok(Some(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_fields_distinguish_numbered_and_implicit_indexes_and_cap_output() {
        let args = &[Value::Integer(6), Value::Integer(-23)];
        let render = |v, _| match v {
            Value::Integer(i) => Ok(i.to_string()),
            _ => Err(Bad),
        };
        assert_eq!(
            formatted("%2$d %% %d %1$s %d", args, render).unwrap(),
            "-23 % 6 6 -23"
        );
        for text in ["%", "%3$s", "%999$s", "%0$s", "%26d", "%n", "%1$", "%1$u"] {
            assert!(formatted(text, args, render).is_err());
        }
        assert_eq!(
            formatted("%1$s%1$s", args, |_, _| Ok("a".repeat(513))),
            Err(Error::Budget)
        );
    }

    fn basket() -> Activity {
        let bytes = include_bytes!("../../tests/basket/Basket.apk");
        crate::Package::inspect(bytes.to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    #[test]
    fn application_is_attached_before_on_create_and_is_not_an_activity() {
        use Call::*;
        use Value::{Application, This};
        let mut app = basket();
        let state = &mut app.state;
        let mut budget = Budget::new(state).unwrap();
        let p = &app.program;
        state.created = false;
        state.attached = false;
        assert_eq!(
            state.platform(p, GetApplication, &[This], &mut budget),
            Ok(Some(Value::Int(0)))
        );
        assert!(
            state
                .platform(p, ApplicationContext, &[This], &mut budget)
                .is_err()
        );
        state.attached = true;
        for (call, receiver) in [
            (GetApplication, This),
            (ApplicationContext, This),
            (ApplicationContext, Application),
        ] {
            assert_eq!(
                state.platform(p, call, &[receiver], &mut budget),
                Ok(Some(Application))
            );
        }
        for receiver in [
            Application,
            Value::Object(0),
            Value::Int(0),
            Value::Resources,
        ] {
            assert!(
                state
                    .platform(p, GetApplication, &[receiver], &mut budget)
                    .is_err()
            );
        }
        assert_eq!(
            state.platform(p, GetResources, &[Application], &mut budget),
            Ok(Some(Value::Resources))
        );
        assert!(
            state
                .framework(
                    p,
                    SetTitle,
                    &[Application, Value::Int(0)],
                    &mut budget.text_bytes
                )
                .is_err()
        );
        assert!(
            state
                .framework(
                    p,
                    BaseCreate,
                    &[Application, Value::Int(0)],
                    &mut budget.text_bytes
                )
                .is_err()
        );
        assert!(!state.created);
    }

    #[test]
    fn nested_activities_share_the_application_without_repeating_its_bootstrap() {
        let bytes = include_bytes!("../../tests/application/Application.apk");
        let mut app = crate::Package::inspect(bytes.to_vec())
            .unwrap()
            .launch()
            .unwrap();
        // Dispatch the same one-receiver call followed by move-result-object
        // through a host frame without rewriting any signed APK method.
        let id = app.program.methods.len();
        app.program.methods.push(Some(crate::dex::Method {
            pairs: 0,
            guard: None,
            registers: 2,
            params: 1,
            ops: vec![
                Op::Invoke {
                    target: Call::GetApplication,
                    argc: 1,
                    args: [1, 0, 0, 0, 0],
                },
                Op::Result(0),
                Op::Return(Some(0)),
            ],
        }));
        for depth in [1, 2, 1] {
            assert_eq!(app.depth(), depth);
            let mut budget = Budget::new(&app.state).unwrap();
            let p = &app.program;
            let frame = Frame::new(p, id, &[Value::This]).unwrap();
            let receiver = app.state.run(p, frame, &mut budget).unwrap().unwrap();
            assert_eq!(receiver, Value::Application);
            let name = app
                .state
                .platform(p, Call::GetPackageName, &[receiver], &mut budget)
                .unwrap()
                .unwrap();
            assert_eq!(name.text(p, &app.state).unwrap(), "dev.orbita.application");
            assert_eq!(app.views()[2].text, "1");
            drop(budget);
            app.click(3).unwrap();
        }
    }

    #[test]
    fn android_private_clipboard_and_toast_require_a_successful_long_press() {
        let mut app = basket();
        let mut second = basket();
        app.click(3).unwrap();
        assert!(app.long_click(0).unwrap());
        assert_eq!(
            app.state.private_clip.as_deref(),
            Some("В корзине 1\nСумма 2")
        );
        assert!(app.take_toast().is_some());
        assert!(second.state.private_clip.is_none() && second.take_toast().is_none());

        // The listener copies new text and posts a toast but fails to return
        // a valid boolean. Neither side effect can escape the failed event.
        app.click(3).unwrap();
        let method = app.state.screen.long_click.unwrap();
        let ops = &mut app.program.methods[method].as_mut().unwrap().ops;
        assert!(matches!(ops.last(), Some(Op::Return(Some(_)))));
        *ops.last_mut().unwrap() = Op::Return(None);
        assert_eq!(app.long_click(0), Err(Bad));
        assert!(app.take_toast().is_none());
        assert_eq!(
            app.state.private_clip.as_deref(),
            Some("В корзине 1\nСумма 2")
        );
        assert_eq!(app.views()[0].text, "В корзине 2\nСумма 4");
    }

    #[test]
    fn android_format_arrays_are_typed_and_local_to_one_event() {
        let app = basket();
        let mut b = Budget::new(&app.state).unwrap();
        assert!(b.array(-1).is_err());
        assert!(matches!(b.array(17), Err(Error::Budget)));
        let a = b.array(16).unwrap();
        assert!(b.store(a, -1, Value::Empty).is_err());
        assert!(b.store(a, 16, Value::Empty).is_err());
        assert!(b.store(a, 0, Value::Clipboard).is_err());
        assert!(b.store(a, 0, a).is_err());
        b.store(a, 15, Value::Integer(-5)).unwrap();
        for _ in 1..ARRAY_COUNT {
            b.array(0).unwrap();
        }
        assert!(matches!(b.array(1), Err(Error::Budget)));
        assert!(
            Budget::new(&app.state)
                .unwrap()
                .store(a, 0, Value::Empty)
                .is_err()
        );
    }
}
