//! A visible menu item or a button on this page may ask the trusted picker
//! for a text document. Neither grants a general-purpose external handoff.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::activity) struct Recipient {
    root: usize,
    method: usize,
}

impl State {
    pub(in crate::activity) fn fragment_document(
        &mut self,
        p: &Program,
        method: usize,
        args: &[Value],
        budget: &Budget,
    ) -> Result<()> {
        let [Value::Fragment, Value::Intent(intent), code] = args else {
            return Err(Bad);
        };
        let plan = p.fragment.ok_or(Bad)?;
        if !(self.fragments.selecting(plan, method)
            || budget.fragment_click(p, self, method, crate::dex::ListenerKind::Document))
            || !self.attached
            || !self.created
            || self.media.is_some()
            || self.camera.pending.is_some()
            || self.pending.is_some()
            || self.intent.incoming_text
            || !self.web.request.url.is_empty()
            || budget.transfer.is_some()
            || budget.selected
            || budget.watching
        {
            return Err(Bad);
        }
        let intents::Draft::TextDocument {
            openable: true,
            mime: Some(mime),
        } = budget.launch_target(*intent)?
        else {
            return Err(Bad);
        };
        let request = MediaRequest {
            mime,
            code: u16::try_from(code.int()?).map_err(|_| Bad)?,
            recipient: Some(Recipient {
                root: self.display_root()?,
                method: plan.result.ok_or(Bad)?,
            }),
        };
        self.revoke_archive();
        self.media = Some(request);
        self.media_view = None;
        Ok(())
    }

    fn verify_recipient(&self, p: &Program, recipient: Recipient, phase: Phase) -> Result<()> {
        if !self.created
            || !self.attached
            || self.fragments.phase != phase
            || !self.fragments.mounted(recipient.root)
            || self.display_root()? != recipient.root
            || p.fragment.and_then(|f| f.result) != Some(recipient.method)
            || self.media.is_some()
            || self.pending.is_some()
            || self.camera.pending.is_some()
        {
            return Err(Bad);
        }
        Ok(())
    }

    pub(in crate::activity) fn document_frame(
        &mut self,
        p: &Program,
        request: MediaRequest,
        result: i32,
        data: Value,
    ) -> Result<Frame> {
        let recipient = request.recipient.ok_or(Bad)?;
        self.verify_recipient(p, recipient, Phase::Ready)?;
        if !matches!((result, data), (-1, Value::Selection) | (0, Value::Int(0))) {
            return Err(Bad);
        }
        let frame = Frame::new(
            p,
            recipient.method,
            &[
                Value::Fragment,
                Value::Int(i32::from(request.code)),
                Value::Int(result),
                data,
            ],
        )?;
        self.fragments.phase = Phase::Receiving;
        Ok(frame)
    }

    // A local document helper receives the original grant and resolver,
    // never the display string or an untrusted URI parsed by the app.
    pub(in crate::activity) fn document_name_frame(
        &self,
        p: &Program,
        caller: usize,
        method: usize,
        args: &[Value],
        budget: &mut Budget,
    ) -> Result<Frame> {
        let plan = p.fragment.ok_or(Bad)?;
        if plan.document_name != Some(method) || !self.fragments.receiving(plan, caller) {
            return Err(Bad);
        }
        self.verify_recipient(
            p,
            Recipient {
                root: self.display_root()?,
                method: caller,
            },
            Phase::Receiving,
        )?;
        budget.document_arguments(args)?;
        Frame::new(p, method, args)
    }

    pub(in crate::activity) fn end_document(
        &mut self,
        p: &Program,
        recipient: Recipient,
    ) -> Result<()> {
        self.verify_recipient(p, recipient, Phase::Receiving)?;
        self.fragments.phase = Phase::Ready;
        Ok(())
    }
}

impl Manager {
    pub(in crate::activity) fn binding_root(&self) -> Result<usize> {
        match (self.phase, self.transaction) {
            (Phase::Inflating(root), Transaction::Committed(_)) => Ok(root),
            _ => Err(Bad),
        }
    }

    pub(in crate::activity) fn current_button(&self, root: usize) -> bool {
        self.phase == Phase::Ready && self.mounted(root)
    }

    pub(super) fn receiving(&self, plan: Plan, method: usize) -> bool {
        plan.result == Some(method)
            && self.phase == Phase::Receiving
            && matches!(self.transaction, Transaction::Mounted { .. })
    }
}
