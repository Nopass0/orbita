//! Activity-local, typed SharedPreferences. A listener sees a store handle
//! and a key. Only a successful event can request an external save.
use super::*;
use crate::dex::Access;
use alloc::collections::BTreeMap;

pub(super) const MAX_STORES: usize = 8;
const MAX_EDITS: usize = 4;
pub(crate) const ENTRIES: usize = 48;
pub(crate) const BYTES: usize = 8192;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Scalar {
    Integer(i32),
    Flag(bool),
    Text(String),
}

impl Scalar {
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Integer(_) => 5,
            Self::Flag(_) => 2,
            Self::Text(t) => 3 + t.len(),
        }
    }
}

pub(crate) fn key(name: &str) -> bool {
    !matches!(name, "." | "..") && !name.contains(['/', '\\']) && crate::xml::visible(name, 64)
}

const SUFFIX: &str = "_preferences";

pub(crate) fn default_name(package: &str) -> Result<String> {
    if !crate::valid_id(package) {
        return Err(Bad);
    }
    let mut name = String::with_capacity(package.len() + SUFFIX.len());
    name.push_str(package);
    name.push_str(SUFFIX);
    if !key(&name) {
        return Err(Bad);
    }
    Ok(name)
}

pub(crate) fn plain(text: &str) -> bool {
    input::valid(text, 256)
}

/// A value snapshot local to one package. Only the trusted adapter may
/// bind this to a user profile. Default instances are memory-only.
#[derive(Default, Clone)]
pub struct Preferences {
    pub(crate) data: BTreeMap<(String, String), Scalar>,
    pub(crate) files: files::tree::Tree,
    // Cache contents never enter the persistent record.
    pub(crate) cache: files::tree::Tree,
    // Shared across local Activity transitions with the cache. Neither
    // this log nor the cache is included in the persistent record.
    pub(super) debug: Option<Arc<logging::DebugLog>>,
    pub(crate) dirty: bool,
    #[cfg(feature = "storage")]
    pub(crate) binding: Option<crate::storage::Binding>,
}

impl Preferences {
    pub(crate) fn check_private(&self) -> Result<()> {
        #[cfg(feature = "storage")]
        if let Some(binding) = &self.binding {
            binding.check_private()?;
        }
        Ok(())
    }

    pub(crate) fn size(&self) -> Result<usize> {
        let total = self
            .data
            .iter()
            .map(|((store, k), v)| 2 + store.len() + k.len() + v.size())
            .sum::<usize>();
        // Sorted keys group each store. This also bounds snapshots supplied
        // by storage and values produced across several Activity instances.
        let mut last = None;
        let mut names = 0;
        for (store, _) in self.data.keys() {
            if last != Some(store) {
                names += 1;
                last = Some(store);
            }
        }
        if total > BYTES || self.data.len() > ENTRIES || names > MAX_STORES {
            return Err(Error::Budget);
        }
        Ok(total)
    }
}

impl Activity {
    /// True after a successful preference or private-file change until
    /// the owning profile acknowledges it. Failed callbacks do not save.
    pub fn needs_save(&self) -> bool {
        self.state.preferences.dirty
    }

    #[cfg(feature = "storage")]
    pub(crate) fn private_values(&mut self) -> &mut Preferences {
        &mut self.state.preferences
    }
}

pub(super) struct Editor {
    store: u8,
    clear: bool,
    changes: BTreeMap<String, Option<Scalar>>,
}

impl State {
    pub(super) fn name(&self, p: &Program, v: Value, b: &mut Budget) -> Result<String> {
        let name = v.text(p, self)?;
        if !key(&name) {
            return Err(Bad);
        }
        b.charge(name.len())?;
        Ok(name)
    }

    pub(super) fn preference_frame(&self, p: &Program, b: &mut Budget) -> Result<Option<Frame>> {
        let Some((store, key)) = b.preference_change.take() else {
            return Ok(None);
        };
        let callback = self.screen.preference_change.ok_or(Bad)?;
        if !self.attached || self.preference_listeners.get(usize::from(store)) != Some(&true) {
            return Err(Bad);
        }
        Frame::new(p, callback, &[Value::This, Value::Store(store), key]).map(Some)
    }

    pub(super) fn preference(
        &mut self,
        p: &Program,
        op: Access,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use Access::*;
        let arg = |i| args.get(i).copied().ok_or(Bad);
        let receiver = arg(0)?;
        let result = match (op, receiver) {
            (
                Open | DefaultStore | DefaultName,
                Value::This | Value::Application | Value::BaseContext,
            ) => {
                // PreferenceManager uses the same MODE_PRIVATE namespace as
                // Context.getSharedPreferences(packageName + "_preferences", 0).
                let name = match op {
                    Open if args.len() == 3 && arg(2)?.int()? == 0 => self.name(p, arg(1)?, b)?,
                    DefaultStore | DefaultName if args.len() == 1 => {
                        b.charge(p.package_name.len() + SUFFIX.len())?;
                        let name = default_name(&p.package_name)?;
                        if op == DefaultName {
                            return Ok(Some(self.keep_text(&name, &mut b.live)?));
                        }
                        name
                    }
                    _ => return Err(Bad),
                };
                let slot = if let Some(i) = self.stores.iter().position(|v| v == &name) {
                    i
                } else {
                    if self.stores.len() >= MAX_STORES {
                        return Err(Error::Budget);
                    }
                    self.stores.push(name);
                    self.stores.len() - 1
                };
                Value::Store(slot as u8)
            }
            (Edit, Value::Store(store)) => {
                if b.editors.len() >= MAX_EDITS {
                    return Err(Error::Budget);
                }
                self.stores.get(usize::from(store)).ok_or(Bad)?;
                b.editors.push(Editor {
                    store,
                    clear: false,
                    changes: BTreeMap::new(),
                });
                Value::Editor((b.editors.len() - 1) as u8)
            }
            (Register | Unregister, Value::Store(i)) => {
                let index = usize::from(i);
                if args.len() != 2
                    || arg(1)? != Value::This
                    || !self.attached
                    || self.screen.preference_change.is_none()
                    || self.stores.get(index).is_none()
                {
                    return Err(Bad);
                }
                *self.preference_listeners.get_mut(index).ok_or(Bad)? = op == Register;
                return Ok(None);
            }
            (Contains | Int | Flag | Text, Value::Store(i)) => {
                self.preferences.check_private()?;
                let store = self.stores.get(usize::from(i)).ok_or(Bad)?.clone();
                let wanted = self.name(p, arg(1)?, b)?;
                let value = self.preferences.data.get(&(store, wanted));
                match (op, value) {
                    (Contains, _) => Value::Int(i32::from(value.is_some())),
                    (Int, Some(Scalar::Integer(n))) => Value::Int(*n),
                    (Flag, Some(Scalar::Flag(v))) => Value::Int(i32::from(*v)),
                    (Text, Some(Scalar::Text(s))) => {
                        b.charge(s.len())?;
                        self.keep_text(&s.clone(), &mut b.live)?
                    }
                    (Int, None) => Value::Int(arg(2)?.int()?),
                    (Flag, None) if matches!(arg(2)?, Value::Int(0 | 1)) => arg(2)?,
                    (Text, None) if arg(2)?.matches(Field::String) => arg(2)?,
                    _ => return Err(Bad),
                }
            }
            (PutInt | PutFlag | PutText | Erase, Value::Editor(i)) => {
                let name = self.name(p, arg(1)?, b)?;
                let value = match op {
                    PutInt => Some(Scalar::Integer(arg(2)?.int()?)),
                    PutFlag => Some(Scalar::Flag(match arg(2)?.int()? {
                        0 => false,
                        1 => true,
                        _ => return Err(Bad),
                    })),
                    PutText if arg(2)? != Value::Int(0) => {
                        let text = arg(2)?.text(p, self)?;
                        if !plain(&text) {
                            return Err(Error::Limit);
                        }
                        b.charge(text.len())?;
                        Some(Scalar::Text(text))
                    }
                    Erase | PutText => None,
                    _ => return Err(Bad),
                };
                let editor = b.editors.get_mut(usize::from(i)).ok_or(Bad)?;
                editor.changes.insert(name, value);
                if editor.changes.len() > ENTRIES {
                    return Err(Error::Budget);
                }
                receiver
            }
            (Clear, Value::Editor(i)) => {
                b.editors.get_mut(usize::from(i)).ok_or(Bad)?.clear = true;
                receiver
            }
            (Apply, Value::Editor(i)) => {
                self.preferences.check_private()?;
                let editor = b.editors.get_mut(usize::from(i)).ok_or(Bad)?;
                let slot = editor.store;
                let store = self.stores.get(usize::from(slot)).ok_or(Bad)?;
                let listening = *self
                    .preference_listeners
                    .get(usize::from(slot))
                    .ok_or(Bad)?;
                // The order of multiple key callbacks and the null key for
                // clear() depend on Android's implementation and target SDK.
                // Reject that case before any changes reach the draft.
                if listening && (editor.clear || editor.changes.len() > 1) {
                    return Err(Error::Framework);
                }
                if b.preference_change.is_some() {
                    return Err(Bad);
                }
                let mut changed = None;
                let data = &mut self.preferences.data;
                if core::mem::take(&mut editor.clear) {
                    data.retain(|(s, _), _| s != store);
                }
                for (key, val) in core::mem::take(&mut editor.changes) {
                    let name = (store.clone(), key);
                    if listening {
                        // Compare the final edit with the previously visible
                        // value. Removing an absent key is also a no-op.
                        if data.get(&name) == val.as_ref() {
                            continue;
                        }
                        changed = Some(name.1.clone());
                    }
                    if let Some(v) = val {
                        data.insert(name, v);
                    } else {
                        data.remove(&name);
                    }
                }
                if listening {
                    let Some(key) = changed else {
                        return Ok(None);
                    };
                    b.charge(key.len())?;
                    b.preference_change = Some((slot, self.keep_text(&key, &mut b.live)?));
                }
                b.charge(self.preferences.size()?)?;
                self.preferences.dirty = true;
                return Ok(None);
            }
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Package;
    fn app() -> Activity {
        Package::inspect(include_bytes!("../../tests/transit/Transit.apk").to_vec())
            .unwrap()
            .launch()
            .unwrap()
    }

    #[test]
    fn android_apply_rolls_back_if_later_operations_in_the_same_event_fail() {
        let mut activity = app();
        let method = activity.state.screen.list_click.unwrap();
        let ops = &mut activity.program.methods[method].as_mut().unwrap().ops;
        assert!(matches!(ops.last(), Some(Op::Return(None))));
        ops.pop();
        assert!(activity.click(15).is_err());
        assert!(activity.state.preferences.data.is_empty());
        assert!(!activity.needs_save());
        assert_eq!(activity.views()[0].text, "Choose a stop");
    }

    #[test]
    fn android_editor_reads_typed_values_only_after_apply_and_rejects_privileged_mode() {
        use Access::*;
        use Value::{Int as Number, Platform as S, This};
        let a = app();
        let mut s = a.state.clone();
        let mut budget = Budget::new(&s).unwrap();
        let mut call = |op, args: &[Value]| s.preference(&a.program, op, args, &mut budget);
        assert!(call(Open, &[This, S("prefs"), Number(1)]).is_err());
        assert!(call(Open, &[This, S("../data"), Number(0)]).is_err());
        let store = call(Open, &[This, S("prefs"), Number(0)]).unwrap().unwrap();
        let editor = call(Edit, &[store]).unwrap().unwrap();
        call(PutInt, &[editor, S("counter"), Number(4)]).unwrap();
        let get = [store, S("counter"), Number(2)];
        assert!(matches!(call(Int, &get), Ok(Some(Number(2)))));
        call(Apply, &[editor]).unwrap();
        assert!(matches!(call(Int, &get), Ok(Some(Number(4)))));
        assert!(call(Flag, &get).is_err());
        call(Erase, &[editor, S("counter")]).unwrap();
        call(Apply, &[editor]).unwrap();
        assert!(matches!(call(Int, &get), Ok(Some(Number(2)))));
        call(PutInt, &[editor, S("test"), Number(5)]).unwrap();
        call(Clear, &[editor]).unwrap();
        call(Apply, &[editor]).unwrap();
        assert!(matches!(
            call(Contains, &[store, S("test")]),
            Ok(Some(Number(1)))
        ));
        call(Clear, &[editor]).unwrap();
        call(Apply, &[editor]).unwrap();
        assert!(matches!(
            call(Contains, &[store, S("test")]),
            Ok(Some(Number(0)))
        ));
    }

    #[test]
    fn android_preference_count_and_serialized_budget_are_independent() {
        let mut v = Preferences::default();
        for i in 0..ENTRIES {
            v.data
                .insert((String::from("x"), i.to_string()), Scalar::Flag(false));
        }
        assert!(v.size().is_ok());
        v.data.insert(
            (String::from("x"), String::from("another")),
            Scalar::Flag(true),
        );
        assert_eq!(v.size(), Err(Error::Budget));
        v.data.clear();
        for i in 0..40 {
            v.data.insert(
                (String::from("x"), i.to_string()),
                Scalar::Text("a".repeat(256)),
            );
        }
        assert_eq!(v.size(), Err(Error::Budget));
    }
}
