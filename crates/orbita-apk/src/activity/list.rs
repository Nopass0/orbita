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
                ) && !matches!(p.resources.layout_for(*layout as u32, p.viewport), Ok([one]) if one.kind==Node::Text)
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
            (Node::Grid, _, id) => match p.resources.layout_for(id as u32, p.viewport)? {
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
                child.bold = item.bold;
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

    pub(super) fn spinner_value(&self, target: Call, args: &[Value]) -> Result<Value> {
        let [Value::Object(list)] = args else {
            return Err(Bad);
        };
        let parent = self.object(*list)?;
        if parent.kind != Node::Spinner {
            return Err(Bad);
        }
        let result = match target {
            Call::SelectedPosition => parent
                .children
                .iter()
                .position(|&index| self.objects.get(index).is_some_and(|o| o.checked))
                .map_or(-1, |p| p as i32),
            Call::SpinnerCount => parent.children.len() as i32,
            _ => return Err(Bad),
        };
        Ok(Value::Int(result))
    }

    pub(super) fn spinner_position(&mut self, args: &[Value], budget: &mut Budget) -> Result<()> {
        let (list, position) = match args {
            [Value::Object(list), Value::Int(pos)]
            | [Value::Object(list), Value::Int(pos), Value::Int(0 | 1)] => (*list, *pos),
            _ => return Err(Bad),
        };
        let parent = self.object(list)?;
        if parent.kind != Node::Spinner {
            return Err(Bad);
        }
        let index = usize::try_from(position).map_err(|_| Bad)?;
        let target = *parent.children.get(index).ok_or(Bad)?;
        let row = self.object(target)?;
        if row.list_item != Some((list, u8::try_from(index).map_err(|_| Bad)?)) {
            return Err(Bad);
        }
        if row.checked {
            return Ok(());
        }
        // A selection before first layout is delivered once by select_initial.
        // Later changes share the current event budget and are coalesced by
        // widget until the outermost DEX frame returns.
        if self.resumed && parent.item_listener && !budget.spinner_updates.contains(&list) {
            if budget.spinner_updates.len() >= NODES {
                return Err(Error::Budget);
            }
            budget.spinner_updates.push(list);
        }
        self.objects[list].text = row.text;
        for i in 0..self.objects[list].children.len() {
            let child = self.objects[list].children[i];
            self.objects.get_mut(child).ok_or(Bad)?.checked = child == target;
        }
        Ok(())
    }

    pub(super) fn dispatch_selections(&mut self, p: &Program, budget: &mut Budget) -> Result<()> {
        // Do not inherit the gesture of the click which set a selection.
        // A callback may schedule another update, but never recurse into
        // itself or gain another instruction budget.
        let gesture = core::mem::take(&mut budget.gesture);
        let result = (|| {
            for _ in 0..NODES {
                if budget.spinner_updates.is_empty() {
                    return Ok(());
                }
                let id = budget.spinner_updates.remove(0);
                if let Some(frame) = self.selected_frame(p, id, budget)?
                    && self.run_stack(p, frame, budget, false)?.is_some()
                {
                    return Err(Bad);
                }
            }
            if budget.spinner_updates.is_empty() { Ok(()) } else { Err(Error::Budget) }
        })();
        budget.gesture = gesture;
        result
    }

    fn selected_frame(
        &self,
        p: &Program,
        list: usize,
        budget: &mut Budget,
    ) -> Result<Option<Frame>> {
        let parent = self.object(list)?;
        if parent.kind != Node::Spinner || !parent.item_listener || parent.children.is_empty() {
            return Ok(None);
        }
        let &item = parent.children.iter()
            .find(|&&index| self.objects.get(index).is_some_and(|o| o.checked))
            .ok_or(Bad)?;
        let (owner, position) = self.object(item)?.list_item.ok_or(Bad)?;
        if owner != list || parent.children.get(usize::from(position)) != Some(&item) {
            return Err(Bad);
        }
        let callback = match &parent.selection {
            Some(handler) => handler.selection(p, self, budget)?,
            None => (self.screen.selected.ok_or(Bad)?, Value::This),
        };
        Self::item_frame(p, callback, list, item, position).map(Some)
    }

    pub(super) fn select_initial(&mut self, p: &Program) -> Result<()> {
        let mut budget = Budget::new(self)?;
        for list in 0..self.objects.len() {
            if let Some(first) = self.selected_frame(p, list, &mut budget)?
                && self.run(p, first, &mut budget)?.is_some()
            {
                return Err(Bad);
            }
        }
        Ok(())
    }

    pub(super) fn list_click(
        &mut self,
        p: &Program,
        item: usize,
        budget: &mut Budget,
    ) -> Result<Option<Frame>> {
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
            if !checked {
                return self.selected_frame(p, list, budget);
            }
        }
        method
            .map(|id| Self::item_frame(p, (id, Value::This), list, item, position))
            .transpose()
    }

    fn item_frame(
        p: &Program,
        (method, receiver): (usize, Value),
        list: usize,
        item: usize,
        position: u8,
    ) -> Result<Frame> {
        // ArrayAdapter.getItemId(position) returns the position as a Java long.
        let [low, high] = wide::words(i64::from(position));
        Frame::new(
            p,
            method,
            &[
                receiver,
                Value::Object(list),
                Value::Object(item),
                Value::Int(i32::from(position)),
                low,
                high,
            ],
        )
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

    #[test]
    fn signed_switchboard_dispatches_both_inherited_listeners_to_their_own_fields() {
        let apk = include_bytes!("../../tests/switchboard/Switchboard.apk");
        let pkg = crate::Package::inspect(apk.to_vec()).unwrap();
        pkg.installable().unwrap();
        let mut app = pkg.launch().unwrap();
        let check = |app: &Activity, city: &str, time: &str| {
            assert_eq!(app.views().len(), 4);
            assert_eq!(app.views()[0].text, city);
            assert_eq!(app.views()[1].text, city);
            assert_eq!(app.views()[2].text, time);
            assert_eq!(app.views()[3].text, time);
        };
        check(&app, "Prague", "Dusk");
        for (index, choice, city, shift) in [
            (1, "Seoul", "Seoul", "Dusk"),
            (3, "Noon", "Seoul", "Noon"),
            (1, "Lima", "Lima", "Noon"),
            (3, "Dawn", "Lima", "Dawn"),
        ] {
            app.click(index).unwrap();
            let row = app.views().iter().position(|v| v.text == choice).unwrap();
            app.click(row).unwrap();
            check(&app, city, shift);
        }
    }

    #[test]
    fn signed_switchboard_coalesces_changes_and_rejects_foreign_callbacks() {
        let launch = || {
            crate::Package::inspect(include_bytes!("../../tests/switchboard/Switchboard.apk").to_vec())
                .unwrap()
                .launch()
                .unwrap()
        };
        let app = launch();
        let other = launch();
        let mut state = app.state.clone();
        let id = app.views()[1].object;
        let spinner = Value::Object(id);
        let mut budget = Budget::new(&state).unwrap();
        budget.gesture = true;
        let handler = state.object(id).unwrap().selection.clone().unwrap();
        assert!(handler.selection(&other.program, &other.state, &mut budget).is_err());
        assert!(handler.task_frame(&app.program, &state, &mut budget).is_err());
        assert!(budget.handlers.is_empty());
        let value = |state: &State, call| {
            state.spinner_value(call, &[spinner]).unwrap().int().unwrap()
        };
        assert_eq!(value(&state, Call::SpinnerCount), 3);
        assert_eq!(value(&state, Call::SelectedPosition), 1);
        for pos in [-2, 3, i32::MAX] {
            assert!(state.spinner_position(&[spinner, Value::Int(pos)], &mut budget).is_err());
        }
        assert!(state.spinner_value(Call::SpinnerCount, &[Value::Object(app.views()[0].object)]).is_err());
        assert!(state.spinner_position(&[spinner, Value::Int(0), Value::Int(2)], &mut budget).is_err());
        state.spinner_position(&[spinner, Value::Int(1)], &mut budget).unwrap();
        assert!(budget.spinner_updates.is_empty());
        for pos in [0, 2, 2] {
            state.spinner_position(&[spinner, Value::Int(pos), Value::Int(1)], &mut budget).unwrap();
        }
        assert_eq!(budget.spinner_updates, [id]);
        assert_eq!(value(&state, Call::SelectedPosition), 2);
        state.dispatch_selections(&app.program, &mut budget).unwrap();
        assert!(budget.gesture && budget.spinner_updates.is_empty());
        assert_eq!(budget.handlers.len(), 1);
        let label = app.views()[0].object;
        assert_eq!(state.objects[label].text, state.objects[id].text);
        assert_ne!(state.objects[label].text, app.state.objects[label].text);

        // Removing the listener before delivery suppresses the queued event.
        state.spinner_position(&[spinner, Value::Int(0)], &mut budget).unwrap();
        state.set_selection_listener(&[spinner, Value::Int(0)], &budget).unwrap();
        state.dispatch_selections(&app.program, &mut budget).unwrap();
        assert_eq!(budget.handlers.len(), 1);
        assert_ne!(state.objects[label].text, state.objects[id].text);
    }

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
