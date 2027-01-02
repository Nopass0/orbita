//! Plain text accepted by visible Android EditText controls. A registered
//! TextWatcher receives only edits to its own field, with a shared budget.
use super::*;

/// Negotiated constraints for one Android EditText. Read-only labels and
/// buttons never expose a keyboard or receive edits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextInput {
    /// Plain-text placeholder from this APK's own resources or code.
    pub hint: String,
    /// Android LengthFilter limit in UTF-16 code units.
    pub max_units: u16,
    /// Whether a user can focus and edit the field.
    pub enabled: bool,
}

pub(super) fn valid(text: &str, max_units: u16) -> bool {
    text.is_empty()
        || crate::xml::visible(text, 512)
            && !text.contains(['\u{061c}', '\u{200e}', '\u{200f}', '\u{2028}', '\u{2029}'])
            && text.encode_utf16().count() <= usize::from(max_units)
}

impl TextInput {
    /// Check the whole replacement. Reject controls, line separators,
    /// directional marks and text exceeding the UTF-16 limit.
    pub fn accepts(&self, text: &str) -> bool {
        self.enabled && valid(text, self.max_units)
    }
}

impl Value {
    pub(super) fn non_null(self) -> Value {
        if self == Value::Int(0) {
            Self::Empty
        } else {
            self
        }
    }

    pub(super) fn snapshot(self, state: &State) -> Result<Value> {
        match self {
            Value::Editable(i) => Ok(state.object(i)?.text.non_null()),
            Value::Int(0) => Err(Bad),
            value if value.matches(Field::String) => Ok(value),
            _ => Err(Bad),
        }
    }
}

impl Activity {
    /// Apply an explicit plain-text user edit to a visible, enabled EditText.
    /// Invalid edits do not mutate the activity or run DEX callbacks.
    pub fn replace_text(&mut self, index: usize, text: &str) -> Result<()> {
        if self.closed {
            return Err(Bad);
        }
        let view = self.views.get_mut(index).ok_or(Bad)?;
        let spec = view.input.as_ref().ok_or(Bad)?;
        if !spec.accepts(text) {
            return Err(Bad);
        }
        if view.text == text {
            return Ok(());
        }
        let field = self.state.object(view.object)?;
        if field.watcher || field.kind == Node::Auto {
            let mut next = self.state.clone();
            next.change_text(&self.program, view.object, text, true)?;
            return self.publish(next);
        }
        let value = self.state.capture(text)?;
        self.state.objects[view.object].text = value;
        view.text.clear();
        view.text.push_str(text);
        Ok(())
    }
}

// One entry per field, two strings per view and a title. Leave 64 extra
// entries for transient formatted strings held in active registers/arrays.
pub(super) const SLOTS: usize = crate::dex::MAX_FIELDS + 2 * NODES + 1 + 64;

impl State {
    /// Called between events only. Keep all strings reachable from a field,
    /// title or widget, then reserve any new strings for the entire event.
    /// Never overwrite a captured string still visible to the application.
    pub(super) fn live_inputs(&self) -> Result<[bool; SLOTS]> {
        let mut used = [false; SLOTS];
        for value in self
            .fields
            .iter()
            .copied()
            .chain(self.groups.values(&self.fields))
            .chain(self.main_queue.values())
            .chain(self.title)
            .chain(self.objects.iter().flat_map(|o| [o.text, o.hint]))
            .chain(
                self.objects
                    .iter()
                    .filter_map(|o| o.listener.as_ref())
                    .flat_map(super::listeners::Click::values),
            )
            .chain(
                self.objects
                    .iter()
                    .filter_map(|o| o.selection.as_deref())
                    .flat_map(super::listeners::Bound::values),
            )
        {
            if let Value::Input(slot) = value {
                *used.get_mut(usize::from(slot)).ok_or(Bad)? = true;
            }
        }
        Ok(used)
    }

    fn capture(&mut self, text: &str) -> Result<Value> {
        self.keep_text(text, &mut self.live_inputs()?)
    }

    pub(super) fn keep_text(&mut self, text: &str, used: &mut [bool; SLOTS]) -> Result<Value> {
        if text.is_empty() {
            return Ok(Value::Empty);
        }
        let i = used.iter().position(|live| !live).ok_or(Error::Budget)?;
        used[i] = true;
        let captured = Arc::from(text);
        if i == self.inputs.len() {
            self.inputs.push(captured);
        } else {
            *self.inputs.get_mut(i).ok_or(Bad)? = captured;
        }
        Ok(Value::Input(i as u16))
    }

    pub(super) fn string_call(
        &self,
        p: &Program,
        call: Call,
        args: &[Value],
        remaining: &mut usize,
    ) -> Result<Value> {
        use Call::*;
        let arg = |i: usize| args.get(i).copied().ok_or(Bad);
        let this = arg(0)?;
        if call == IsSpace {
            let unit = u16::try_from(this.int()?).map_err(|_| Bad)?;
            return Ok(Value::Int(i32::from(java_space(unit))));
        }
        let value = this.snapshot(self)?;
        if call == Snapshot {
            return Ok(value);
        }
        let mut read = |v: Value| -> Result<_> {
            let text = v.string_ref(p, self)?;
            *remaining = remaining.checked_sub(text.len()).ok_or(Error::Budget)?;
            Ok(text)
        };
        let s = read(value)?;
        let offset = |i| usize::try_from(arg(i)?.int()?).map_err(|_| Bad);
        let n = match call {
            Length => s.encode_utf16().count() as i32,
            IsEmpty => i32::from(s.is_empty()),
            CharAt => i32::from(s.encode_utf16().nth(offset(1)?).ok_or(Bad)?),
            CodePointCount => {
                let begin = offset(1)?;
                let end = offset(2)?;
                if begin > end || end > s.encode_utf16().count() {
                    return Err(Bad);
                }
                // Boundaries may split a surrogate pair. Java counts the
                // unpaired code unit as one code point in this case.
                char::decode_utf16(s.encode_utf16().skip(begin).take(end - begin)).count() as i32
            }
            ContentEquals => {
                let other = arg(1)?;
                i32::from(
                    other != Value::Int(0) && other.matches(Field::String) && s == read(other)?,
                )
            }
            _ => return Err(Bad),
        };
        Ok(Value::Int(n))
    }
}

impl Value {
    pub(super) fn string_ref<'a>(
        self,
        p: &'a Program,
        state: &'a State,
    ) -> Result<alloc::borrow::Cow<'a, str>> {
        use alloc::borrow::Cow;
        Ok(match self {
            Self::String(i) => Cow::Borrowed(p.strings.get(usize::from(i)).ok_or(Bad)?.as_str()),
            Self::Resource(i) => Cow::Borrowed(p.resources.text(i)?),
            Self::Number(i) => Cow::Owned(i.to_string()),
            Self::Empty => Cow::Borrowed(""),
            Self::Platform(text) => Cow::Borrowed(text),
            Self::PackageName => Cow::Borrowed(&p.package_name),
            Self::ProviderAuthority => Cow::Borrowed(
                p.provider
                    .as_ref()
                    .and_then(|plan| plan.authority.as_deref())
                    .ok_or(Bad)?,
            ),
            Self::ClassName(id) => Cow::Borrowed(id.name(p)?),
            Self::Input(i) => Cow::Borrowed(state.inputs.get(usize::from(i)).ok_or(Bad)?.as_ref()),
            _ => return Err(Bad),
        })
    }
}

// java.lang.Character.isWhitespace(char) excludes nonbreaking spaces
// and NEL but includes the four ASCII information separators.
fn java_space(unit: u16) -> bool {
    match unit {
        0x1c..=0x1f => true,
        0x85 | 0xa0 | 0x2007 | 0x202f => false,
        _ => char::from_u32(u32::from(unit)).is_some_and(char::is_whitespace),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORDS: &[u8] = include_bytes!("../../tests/words/Words.apk");

    fn words() -> Activity {
        crate::Package::inspect(WORDS.to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    #[test]
    fn android_edit_buffers_do_not_alias_completed_strings_or_inactive_widgets() {
        let mut activity = words();
        activity.replace_text(1, "orbita").unwrap();
        let entry = activity.views[1].object;
        let live = Value::Editable(entry);
        let saved = live.snapshot(&activity.state).unwrap();
        activity.state.title = Some(saved);
        for _ in 0..100 {
            for value in ["1", "2", "3"] {
                activity.replace_text(1, value).unwrap();
            }
        }
        let p = &activity.program;
        let state = &mut activity.state;
        assert!(state.inputs.len() <= 3);
        assert_eq!(saved.text(p, state).unwrap(), "orbita");
        assert_eq!(live.snapshot(state).unwrap().text(p, state).unwrap(), "3");
        let target = Value::Object(entry);
        let mut budget = 256;
        state
            .framework(p, Call::SingleLine, &[target], &mut budget)
            .unwrap();
        state
            .framework(p, Call::InputType, &[target, Value::Int(1)], &mut budget)
            .unwrap();
        assert!(matches!(
            state.framework(p, Call::InputType, &[target, Value::Int(0x81)], &mut budget),
            Err(Error::Framework)
        ));
        state
            .framework(p, Call::SetEnabled, &[target, Value::Int(0)], &mut budget)
            .unwrap();
        state
            .framework(p, Call::SetHint, &[target, saved], &mut budget)
            .unwrap();
        let (views, _) = state.visible(p).unwrap();
        activity.views = views;
        let input = activity.views[1].input.as_ref().unwrap();
        assert_eq!(input.hint, "orbita");
        assert!(!input.enabled);
        assert_eq!(activity.replace_text(1, "hidden"), Err(Bad));
        assert_eq!(activity.views[1].text, "3");
    }

    #[test]
    fn android_java_char_indices_and_scan_budget_follow_utf16() {
        let mut activity = words();
        activity.replace_text(1, "x🌏y").unwrap();
        let live = Value::Editable(activity.views[1].object);
        let state = &activity.state;
        let saved = live.snapshot(state).unwrap();
        let mut budget = 1024;
        let mut call = |c, args: &[Value]| {
            state
                .string_call(&activity.program, c, args, &mut budget)?
                .int()
        };
        assert_eq!(call(Call::Length, &[live]), Ok(4));
        assert_eq!(call(Call::CharAt, &[saved, Value::Int(1)]), Ok(0xd83c));
        assert_eq!(call(Call::CharAt, &[saved, Value::Int(2)]), Ok(0xdf0f));
        assert_eq!(call(Call::CharAt, &[saved, Value::Int(4)]), Err(Bad));
        assert_eq!(call(Call::ContentEquals, &[saved, saved]), Ok(1));
        assert_eq!(call(Call::ContentEquals, &[saved, Value::Int(0)]), Ok(0));
        for (first, end, expected) in [
            (0, 4, Ok(3)),
            (1, 3, Ok(1)),
            (2, 3, Ok(1)),
            (-1, 2, Err(Bad)),
            (3, 1, Err(Bad)),
            (0, 5, Err(Bad)),
        ] {
            assert_eq!(
                call(
                    Call::CodePointCount,
                    &[saved, Value::Int(first), Value::Int(end)]
                ),
                expected
            );
        }
        let mut remaining = 5;
        assert!(matches!(
            state.string_call(&activity.program, Call::Length, &[live], &mut remaining),
            Err(Error::Budget)
        ));
    }
}
