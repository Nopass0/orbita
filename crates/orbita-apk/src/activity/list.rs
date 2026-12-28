//! A literal Android ArrayAdapter binds bounded static text from the program.
//! Layouts, listeners, IDs and arrays never resolve outside this Activity.
use super::*;
use crate::resources::Choice;

const SIMPLE_LIST_ITEM_1: i32 = 0x0109_0003;
const SIMPLE_SPINNER: i32 = 0x0109_0008;
const SIMPLE_SPINNER_DROPDOWN: i32 = 0x0109_0009;
const SIMPLE_DROPDOWN: i32 = 0x0109_000a;
const SIMPLE_SINGLE: i32 = 0x0109_000f;
const SIMPLE_MULTIPLE: i32 = 0x0109_0010;

#[derive(Clone, Copy)]
pub(super) struct Adapter {
    key: u8,
    layout: i32,
}

impl Program {
    pub(super) fn words(&self, array: Value) -> Result<&[u16]> {
        let Value::Strings(slot) = array else {
            return Err(Bad);
        };
        self.arrays
            .get(usize::from(slot))
            .map(Vec::as_slice)
            .ok_or(Bad)
    }

    pub(super) fn word(&self, array: Value, index: Value) -> Result<Value> {
        let pos = usize::try_from(index.int()?).map_err(|_| Bad)?;
        let label = self.words(array)?.get(pos).copied().ok_or(Bad)?;
        Ok(Value::String(label))
    }
}

impl Budget {
    pub(super) fn allocate_adapter(&mut self) -> Result<Value> {
        if self.adapters.len() >= 4 {
            return Err(Error::Budget);
        }
        let slot = self.adapters.len() as u8;
        self.adapters.push(None);
        Ok(Value::Adapter(slot))
    }

    pub(super) fn adapter(
        &mut self,
        state: &mut State,
        p: &Program,
        call: Call,
        args: &[Value],
    ) -> Result<()> {
        if !state.created {
            return Err(Error::Framework);
        }
        let get = |slot: u8| {
            self.adapters
                .get(usize::from(slot))
                .copied()
                .flatten()
                .ok_or(Bad)
        };
        match (call, args) {
            (
                Call::AdapterInit,
                [
                    Value::Adapter(i),
                    Value::This | Value::Application,
                    Value::Int(layout),
                    Value::Strings(key),
                ],
            ) => {
                if !matches!(
                    *layout,
                    SIMPLE_LIST_ITEM_1
                        | SIMPLE_SPINNER
                        | SIMPLE_DROPDOWN
                        | SIMPLE_SINGLE
                        | SIMPLE_MULTIPLE
                ) && !matches!(p.resources.layout(*layout as u32), Ok([one]) if one.kind==Node::Text)
                {
                    return Err(Error::Framework);
                }
                let slot = self.adapters.get_mut(usize::from(*i)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                p.words(Value::Strings(*key))?;
                *slot = Some(Adapter {
                    key: *key,
                    layout: *layout,
                });
                Ok(())
            }
            (Call::SetDropDown, [Value::Adapter(i), Value::Int(SIMPLE_SPINNER_DROPDOWN)])
                if get(*i)?.layout == SIMPLE_SPINNER =>
            {
                Ok(())
            }
            (Call::SetAdapter, [Value::This, Value::Adapter(i)]) if state.screen.list_activity => {
                let adapter = get(*i)?;
                let target = state.list_target()?;
                state.bind_list(p, target, adapter)
            }
            (Call::BindAdapter(kind), [Value::Object(target), Value::Adapter(i)])
                if state.object(*target)?.kind == kind =>
            {
                state.bind_list(p, *target, get(*i)?)
            }
            _ => Err(Error::Framework),
        }
    }
}

impl State {
    fn list_target(&mut self) -> Result<usize> {
        let list_id = crate::dex::ANDROID_LIST as i32;
        if self.content.is_none() {
            if self.objects.len() >= NODES {
                return Err(Error::Budget);
            }
            let mut list = Object::new(Node::List);
            list.id = list_id;
            list.ready = true;
            self.content = Some(self.objects.len());
            self.objects.push(list);
        }
        let index = self.find(list_id)?.object()?;
        if self.object(index)?.kind != Node::List {
            return Err(Bad);
        }
        Ok(index)
    }

    fn bind_list(&mut self, p: &Program, target: usize, adapter: Adapter) -> Result<()> {
        let list = self.object(target)?;
        let words = p.words(Value::Strings(adapter.key))?;
        if !list.children.is_empty() || words.is_empty() {
            return Err(Bad);
        }
        if words.len() > NODES - self.objects.len() {
            return Err(Error::Budget);
        }
        let picker = list.picker;
        let style = match (list.kind, picker.choice, adapter.layout) {
            (Node::List, Choice::Plain, SIMPLE_LIST_ITEM_1)
            | (Node::List, Choice::Single, SIMPLE_SINGLE)
            | (Node::List, Choice::Multiple, SIMPLE_MULTIPLE)
            | (Node::Auto, _, SIMPLE_DROPDOWN)
            | (Node::Spinner, _, SIMPLE_SPINNER)
            | (Node::Grid, _, SIMPLE_LIST_ITEM_1) => None,
            (Node::Grid, _, id) => match p.resources.layout(id as u32)? {
                [one] if one.kind == Node::Text => Some(one),
                _ => return Err(Bad),
            },
            _ => return Err(Error::Framework),
        };
        let spinner = list.kind == Node::Spinner;
        for (position, &label) in words.iter().enumerate() {
            let text = p.strings.get(usize::from(label)).ok_or(Bad)?;
            if !input::valid(text, MAX_UNITS) {
                return Err(Bad);
            }
            let mut child = Object::new(Node::Text);
            child.ready = true;
            child.text = Value::String(label);
            child.list_item = Some((target, position as u8));
            if let Some(item) = style {
                child.size = item.size;
                child.color = item.color;
                child.centered = item.centered;
                child.right_aligned = item.right_aligned;
                child.padding = item.padding;
            }
            if picker.width != 0 {
                child.padding[3] += u16::from(picker.row_gap);
            }
            if spinner && position == 0 {
                child.checked = true;
                self.objects[target].text = child.text;
            }
            let index = self.objects.len();
            self.objects[target].children.push(index);
            self.objects.push(child);
        }
        Ok(())
    }

    pub(super) fn row_kind(&self, item: usize) -> Result<Widget> {
        let list = self.object(item)?.list_item.ok_or(Bad)?.0;
        let parent = self.object(list)?;
        Ok(if parent.kind == Node::Grid {
            Widget::GridCell
        } else if parent.picker.choice != Choice::Plain {
            Widget::ChoiceRow
        } else {
            Widget::ListRow
        })
    }

    pub(super) fn row_enabled(&self, list: usize) -> Result<bool> {
        let parent = self.object(list)?;
        Ok(parent.enabled
            && match parent.kind {
                Node::Auto | Node::Spinner => parent.expanded,
                Node::Grid => parent.item_listener,
                Node::List => {
                    parent.picker.choice != Choice::Plain
                        || self.screen.list_click.is_some()
                        || parent.item_listener
                }
                _ => false,
            })
    }

    pub(super) fn close_pickers(&mut self) {
        for object in &mut self.objects {
            object.expanded = false;
        }
    }

    pub(super) fn select_initial(&mut self, p: &Program) -> Result<()> {
        // Bind callbacks after onCreate, when the rest of the view hierarchy
        // and the listener fields have been initialized. No recursive tasks.
        let mut budget = Budget::new(self)?;
        let n = self.objects.len();
        for list in 0..n {
            let parent = self.object(list)?;
            if parent.kind != Node::Spinner || !parent.item_listener {
                continue;
            }
            let Some(&item) = parent.children.first() else {
                continue;
            };
            let first = self.item_frame(p, self.screen.selected.ok_or(Bad)?, list, item, 0)?;
            self.run(p, first, &mut budget)?;
        }
        Ok(())
    }

    pub(super) fn list_click(&mut self, p: &Program, item: usize) -> Result<Option<Frame>> {
        let Some((list, position)) = self.object(item)?.list_item else {
            return Ok(None);
        };
        let parent = self.object(list)?;
        if !self.row_enabled(list)? || parent.children.get(usize::from(position)) != Some(&item) {
            return Err(Bad);
        }
        let spinner = parent.kind == Node::Spinner;
        let multiple = parent.picker.choice == Choice::Multiple;
        let checked = self.object(item)?.checked;
        let method = match parent.kind {
            Node::Spinner if parent.item_listener && !checked => self.screen.selected,
            Node::Spinner => None,
            Node::List | Node::Grid if parent.item_listener => self.screen.item_click,
            Node::List => self.screen.list_click,
            _ => return Err(Bad),
        };
        if multiple {
            self.objects[item].checked = !checked;
        } else {
            for i in 0..self.objects[list].children.len() {
                let child = self.objects[list].children[i];
                self.objects.get_mut(child).ok_or(Bad)?.checked = child == item;
            }
        }
        if spinner {
            self.objects[list].text = self.objects[item].text;
            self.close_pickers();
        }
        method
            .map(|id| self.item_frame(p, id, list, item, position))
            .transpose()
    }

    fn item_frame(
        &self,
        p: &Program,
        method: usize,
        list: usize,
        item: usize,
        position: u8,
    ) -> Result<Frame> {
        let mut frame = Frame::new(
            p,
            method,
            &[
                Value::This,
                Value::Object(list),
                Value::Object(item),
                Value::Int(i32::from(position)),
                Value::Int(0),
                Value::Int(0),
            ],
        )?;
        // Java long row IDs cannot be partially read as ints or references.
        let end = usize::from(p.methods[method].as_ref().ok_or(Bad)?.registers);
        frame.regs[end - 2..end].fill(None);
        Ok(frame)
    }
}

impl Activity {
    /// Whether a visible text field forwards its accepted edits to Android.
    pub fn observes_input(&self) -> bool {
        self.views
            .iter()
            .any(|v| v.input.is_some() && self.state.objects[v.object].watcher)
    }

    /// Keep picker controls anchored when opening or filtering choices.
    pub fn has_picker(&self) -> bool {
        self.views.iter().any(|v| {
            matches!(
                self.state.objects[v.object].kind,
                Node::Auto | Node::Spinner
            )
        })
    }

    /// Does the visible Activity own an expanded Spinner or suggestion list?
    pub fn picker_open(&self) -> bool {
        self.views
            .iter()
            .any(|v| self.state.objects[v.object].expanded)
    }

    /// Consume Back locally without finishing the Activity or calling DEX.
    pub fn dismiss_picker(&mut self) -> Result<bool> {
        if !self.picker_open() {
            return Ok(false);
        }
        let mut next = self.state.clone();
        next.close_pickers();
        self.publish(next)?;
        Ok(true)
    }

    /// Fit a GridView to the current logical window width. Only the view
    /// projection changes. Item positions and object identities stay fixed.
    /// Return the full column count and the Android inter-column gap.
    pub fn arrange_grid(&mut self, width: u16) -> Option<(usize, u8)> {
        let index = self.views.iter().position(|v| v.kind == Widget::GridCell)?;
        let list = self.state.objects[self.views[index].object].list_item?.0;
        let spec = self.state.objects[list].picker;
        let w = usize::from(width);
        let gap = usize::from(spec.gap);
        let n = if spec.columns == 0 {
            (w + gap) / (usize::from(spec.width).max(1) + gap)
        } else {
            usize::from(spec.columns)
        };
        let cols = n.clamp(1, 6).min(((w + gap) / (44 + gap)).max(1));
        let n = self.views[index..]
            .iter()
            .take_while(|v| v.kind == Widget::GridCell)
            .count();
        for cells in self.views[index..index + n].chunks_mut(cols) {
            let count = cells.len() as u8;
            for cell in cells {
                cell.columns = count;
            }
        }
        Some((cols, spec.gap))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Only the locally authored fixture is run in host tests.
    fn transit(tag: &str) -> Activity {
        let pkg =
            crate::Package::inspect(include_bytes!("../../tests/transit/Transit.apk").to_vec())
                .unwrap()
                .with_language(tag);
        assert_eq!(pkg.compatible(), Ok(()));
        assert_eq!(
            pkg.info().label,
            if tag == "ru" {
                "Маршрут"
            } else {
                "Transit"
            }
        );
        pkg.launch().unwrap()
    }

    #[test]
    fn list_position_and_identity_survive_selection_and_language_fallback() {
        let mut app = transit("ru");
        assert_eq!(app.views().len(), 31);
        assert_eq!(app.views()[0].text, "Выберите остановку");
        assert_eq!(app.views()[1].text, "Marina");
        assert!(
            app.views()[1..]
                .iter()
                .all(|v| v.kind == Widget::ListRow && v.interactive)
        );
        assert_eq!(app.click(0), Err(Bad));
        assert_eq!(app.click(31), Err(Bad));
        let last = app.views()[30].identity();
        app.click(30).unwrap();
        assert_eq!(app.views()[0].text, "№ 30 · Lighthouse");
        assert!(app.views()[30].checked);
        app.click(1).unwrap();
        assert_eq!(app.views()[0].text, "№ 1 · Marina");
        assert!(app.views()[1].checked && !app.views()[30].checked);
        assert_eq!(app.views()[30].identity(), last);
        let mut other = transit("fr");
        assert_eq!(other.views()[0].text, "Choose a stop");
        other.click(20).unwrap();
        assert_eq!(other.views()[0].text, "20 · Fraser Street");
    }

    #[test]
    fn list_read_errors_and_invalid_callbacks_rollback_the_selection() {
        let mut app = transit("");
        assert_eq!(
            app.program.word(Value::Strings(0), Value::Int(-1)).err(),
            Some(Bad)
        );
        assert_eq!(
            app.program.word(Value::Strings(0), Value::Int(30)).err(),
            Some(Bad)
        );
        assert_eq!(
            app.program.word(Value::Array(0), Value::Int(1)).err(),
            Some(Bad)
        );
        app.click(3).unwrap();
        let before = app.views().to_vec();
        let k = app.state.screen.list_click.unwrap();
        let method = app.program.methods[k].as_mut().unwrap();
        // Reading half a long as an int must fail, even if the callback
        // already displayed a new destination earlier in this event.
        let n = method.ops.len();
        method.ops.insert(n - 1, Op::Move(0, method.registers - 1));
        assert_eq!(app.click(4), Err(Bad));
        assert_eq!(app.views(), before);
    }

    #[test]
    fn adapter_constructor_and_binding_have_no_implicit_permissions() {
        let mut app = transit("");
        let p = &app.program;
        let mut b = Budget::new(&app.state).unwrap();
        let obj = b.allocate_adapter().unwrap();
        let set = [Value::This, obj];
        assert_eq!(
            b.adapter(&mut app.state, p, Call::SetAdapter, &set),
            Err(Bad)
        );
        let mut args = [obj, Value::This, Value::Int(0), Value::Strings(0)];
        assert_eq!(
            b.adapter(&mut app.state, p, Call::AdapterInit, &args),
            Err(Error::Framework)
        );
        args[2] = Value::Int(SIMPLE_LIST_ITEM_1);
        b.adapter(&mut app.state, p, Call::AdapterInit, &args)
            .unwrap();
        assert_eq!(
            b.adapter(&mut app.state, p, Call::AdapterInit, &args),
            Err(Bad)
        );
        assert_eq!(
            b.adapter(&mut app.state, p, Call::SetAdapter, &set),
            Err(Bad)
        );
        for _ in 1..4 {
            b.allocate_adapter().unwrap();
        }
        assert_eq!(b.allocate_adapter().err(), Some(Error::Budget));
    }
}
