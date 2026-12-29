//! Activity fields and platform objects are never Fragment storage.
//! Only a newly inflated, detached page may contribute view handles.
use super::*;
use crate::dex::FragmentField;

impl State {
    pub(in crate::activity) fn fragment_field(
        &mut self,
        p: &Program,
        frame: &mut Frame,
        index: usize,
        (actor, register): (u8, u8),
        store: bool,
    ) -> Result<()> {
        let plan = p.fragment.ok_or(Bad)?;
        let Field::Fragment(slot) = *p.fields.get(index).ok_or(Bad)? else {
            return Err(Bad);
        };
        if !self.created
            || !self.attached
            || self.pending.is_some()
            || frame.get(actor)? != Value::Fragment
        {
            return Err(Bad);
        }
        if !store {
            let allowed = match slot {
                FragmentField::MenuItem => {
                    self.fragments.creating_menu(plan, frame.method)
                        || self.fragments.selecting(plan, frame.method)
                }
                _ => {
                    (matches!(self.fragments.transaction, Transaction::Committed(_))
                        && self.fragments.in_view(plan, frame.method))
                        || self.fragments.selecting(plan, frame.method)
                        || self.fragments.receiving(plan, frame.method)
                            && matches!(slot, FragmentField::View(Some(Node::Text | Node::Button)))
                }
            };
            if !allowed {
                return Err(Bad);
            }
            frame.put(register, *self.fields.get(index).ok_or(Bad)?);
            return Ok(());
        }
        let value = frame.get(register)?;
        match (slot, value, self.fragments.phase) {
            (FragmentField::MenuItem, Value::MenuItem(id), Phase::CreatingMenu)
                if self.fragments.creating_menu(plan, frame.method) =>
            {
                self.fragments.options.item_id(p, id)?;
            }
            (FragmentField::MenuItem, Value::Int(0), Phase::CreatingMenu)
                if self.fragments.creating_menu(plan, frame.method) => {}
            (FragmentField::String, Value::String(id), Phase::Ready)
                if frame.method == plan.init
                    && p.strings.get(usize::from(id)).is_some()
                    && matches!(
                        self.fragments.transaction,
                        Transaction::Idle | Transaction::Begun
                    ) => {}
            (FragmentField::View(expected), Value::Object(id), Phase::Inflating(root))
                if Some(frame.method) == plan.view
                    && matches!(self.fragments.transaction, Transaction::Committed(_)) =>
            {
                let view = self.object(id)?;
                if !self.object(root)?.detached
                    || view.frame.is_none_or(|(owner, _)| owner != root)
                    || !match expected {
                        None => true,
                        Some(Node::Text) => matches!(view.kind, Node::Text | Node::Button),
                        Some(kind) => view.kind == kind,
                    }
                {
                    return Err(Bad);
                }
            }
            _ => return Err(Bad),
        }
        *self.fields.get_mut(index).ok_or(Bad)? = value;
        Ok(())
    }
}
