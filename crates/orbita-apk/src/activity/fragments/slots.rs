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
            if !matches!(self.fragments.transaction, Transaction::Committed(_))
                || !self.fragments.in_view(plan, frame.method)
            {
                return Err(Bad);
            }
            frame.put(register, *self.fields.get(index).ok_or(Bad)?);
            return Ok(());
        }
        let value = frame.get(register)?;
        match (slot, value, self.fragments.phase) {
            (FragmentField::String, Value::String(id), Phase::Ready)
                if frame.method == plan.init
                    && p.strings.get(usize::from(id)).is_some()
                    && matches!(
                        self.fragments.transaction,
                        Transaction::Idle | Transaction::Begun
                    ) => {}
            (FragmentField::View(expected), Value::Object(id), Phase::Inflating(root))
                if frame.method == plan.view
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
