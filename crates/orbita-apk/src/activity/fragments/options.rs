//! A menu is part of one Activity's committed Fragment. The APK's signed
//! resource table owns its labels and order. Only visibility is mutable.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Options {
    pub(super) requested: bool,
    pub(super) inflated: Option<u32>,
    hidden: u32,
}

impl Options {
    pub(super) fn item_id(self, p: &Program, index: u8) -> Result<u32> {
        Ok(p.resources
            .menu_entries(self.inflated.ok_or(Bad)?)?
            .get(usize::from(index))
            .ok_or(Bad)?
            .id)
    }

    fn find(self, p: &Program, id: u32) -> Result<Option<u8>> {
        Ok(p.resources
            .menu_entries(self.inflated.ok_or(Bad)?)?
            .iter()
            .position(|item| item.id == id)
            .map(|i| i as u8))
    }

    fn visible(self, index: u8) -> bool {
        self.hidden & (1 << index) == 0
    }
}

impl Manager {
    pub(super) fn creating_menu(&self, plan: Plan, method: usize) -> bool {
        plan.options == Some(method)
            && self.phase == Phase::CreatingMenu
            && matches!(self.transaction, Transaction::Committed(_))
    }
    pub(super) fn selecting(&self, plan: Plan, method: usize) -> bool {
        plan.select == Some(method)
            && self.phase == Phase::Selecting
            && matches!(self.transaction, Transaction::Mounted { .. })
    }

    pub(super) fn option_call(
        &mut self,
        p: &Program,
        plan: Plan,
        method: usize,
        op: FragmentOp,
        args: &[Value],
    ) -> Result<Option<Value>> {
        use FragmentOp::*;
        use Value::*;
        let requesting = self.phase == Phase::Ready
            && matches!(self.transaction, Transaction::Committed(_))
            && plan.create == Some(method)
            && plan.options.is_some()
            && plan.select.is_some();
        let creating = self.creating_menu(plan, method);
        let selecting = self.selecting(plan, method);
        let menu = &mut self.options;
        match (op, args) {
            (HasOptions, [Fragment, Int(1)]) if requesting && !menu.requested => {
                menu.requested = true;
                Ok(None)
            }
            (InflateMenu, [MenuInflater, Int(id), Menu])
                if creating && menu.requested && menu.inflated.is_none() =>
            {
                p.resources.menu_entries(*id as u32)?;
                menu.inflated = Some(*id as u32);
                Ok(None)
            }
            (FindItem, [Menu, Int(id)]) if creating => {
                Ok(Some(menu.find(p, *id as u32)?.map_or(Int(0), MenuItem)))
            }
            (ShowItem, [MenuItem(i), Int(flag @ (0 | 1))]) if creating || selecting => {
                menu.item_id(p, *i)?;
                if *flag == 0 {
                    menu.hidden |= 1 << i;
                } else {
                    menu.hidden &= !(1 << i);
                }
                Ok(Some(MenuItem(*i)))
            }
            (ItemId, [MenuItem(i)]) if selecting => Ok(Some(Int(menu.item_id(p, *i)? as i32))),
            _ => Err(Bad),
        }
    }

    fn ready(&self) -> bool {
        self.phase == Phase::Ready && matches!(self.transaction, Transaction::Mounted { .. })
    }
}

impl Activity {
    fn active_options(&self) -> Option<Options> {
        let manager = &self.state.fragments;
        (!self.closed
            && self.state.camera.pending.is_none()
            && self.state.media.is_none()
            && self.state.pending.is_none()
            && manager.ready())
        .then_some(manager.options)
    }

    /// Visible action IDs and localized titles of the current foreground page.
    pub fn options(&self) -> impl Iterator<Item = (u32, &str)> {
        let menu = self.active_options().unwrap_or_default();
        let res = &self.program.resources;
        let entries = menu
            .inflated
            .and_then(|id| res.menu_entries(id).ok())
            .unwrap_or_default();
        entries
            .iter()
            .enumerate()
            .filter_map(move |(index, entry)| {
                if !menu.visible(index as u8) {
                    return None;
                }
                Some((entry.id, res.text(entry.title).ok()?))
            })
    }

    pub(in crate::activity) fn option_frame(&self, id: u32) -> Result<(State, Frame)> {
        let p = &self.program;
        let menu = self.active_options().ok_or(Bad)?;
        let index = menu.find(p, id)?.filter(|&i| menu.visible(i)).ok_or(Bad)?;
        let method = p.fragment.and_then(|f| f.select).ok_or(Bad)?;
        let mut state = self.state.clone();
        let frame = Frame::new(p, method, &[Value::Fragment, Value::MenuItem(index)])?;
        state.fragments.phase = Phase::Selecting;
        Ok((state, frame))
    }

    /// Dispatch a visible action in a fresh protected event. This is not an
    /// external handoff gesture. A failure discards all page and menu updates.
    pub fn select_option(&mut self, id: u32) -> Result<bool> {
        let (mut state, frame) = self.option_frame(id)?;
        let mut budget = Budget::new(&state)?;
        let p = &self.program;
        let result = state.run(p, frame, &mut budget)?;
        drop(budget);
        self.finish_option(state, result)
    }

    pub(in crate::activity) fn finish_option(
        &mut self,
        mut state: State,
        result: Option<Value>,
    ) -> Result<bool> {
        if state.pending.is_some()
            || state.camera.pending.is_some()
            || state.media.is_some_and(|m| m.recipient.is_none())
            || state.fragments.phase != Phase::Selecting
        {
            return Err(Bad);
        }
        let Some(Value::Int(handled @ (0 | 1))) = result else {
            return Err(Bad);
        };
        if handled == 0 && state.media.is_some() {
            return Err(Bad);
        }
        state.fragments.phase = Phase::Ready;
        self.publish(state)?;
        Ok(handled == 1)
    }
}
