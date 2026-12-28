//! Outbound SEND carries one plain string. Neither the chooser title nor a
//! component, URI, permission or Android object crosses into the picker.
use super::*;
#[cfg(test)]
mod tests;

pub(super) const SEND: &str = "android.intent.action.SEND";
pub(super) const PLAIN: &str = "text/plain";
pub(super) const EXTRA_TEXT: &str = "android.intent.extra.TEXT";

/// One immutable, untrusted line for the system's text-sharing dialog.
/// The sender cannot specify a recipient or learn which app was chosen.
#[derive(Clone, PartialEq, Eq)]
pub struct ShareText(Arc<str>);

impl ShareText {
    /// Exact EXTRA_TEXT captured at startActivity. Require user review before delivery.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl core::fmt::Debug for ShareText {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("ShareText(..)")
    }
}

#[derive(Default)]
pub(in crate::activity) struct Outgoing {
    typed: bool,
    text: Option<ShareText>,
    // Keep the previous explicit SEND failure for callers such as sView.
    // A failed explicit request must never become an implicit one.
    named: bool,
    data: bool,
}

impl Outgoing {
    pub(super) fn payload(&self) -> Result<&ShareText> {
        if self.named && self.data {
            return Err(Error::TargetUnavailable);
        }
        if self.named || self.data || !self.typed {
            return Err(Bad);
        }
        self.text.as_ref().ok_or(Bad)
    }
}

impl Intent {
    pub(in crate::activity) fn can_share(&self) -> bool {
        !self.incoming_text && self.link.is_none()
    }
}

impl Budget {
    pub(super) fn outgoing(&self, id: u8) -> Result<&Outgoing> {
        match self.intents.get(usize::from(id)) {
            Some(Some(Draft::Send(request))) => Ok(request),
            _ => Err(Bad),
        }
    }

    fn sequence(&self, state: &State, value: Value) -> Result<Value> {
        match value {
            Value::Styled(id) => self.styles.plain(id),
            _ => value.snapshot(state),
        }
    }
}

impl State {
    pub(super) fn create_chooser(
        &self,
        p: &Program,
        b: &mut Budget,
        source: u8,
        title: Value,
    ) -> Result<Value> {
        b.outgoing(source)?.payload()?;
        // Validate the optional title but never let an APK label a system decision.
        if title != Value::Int(0) {
            let title = b.sequence(self, title)?.string_ref(p, self)?;
            b.charge(title.len())?;
            if !preferences::plain(&title) {
                return Err(Bad);
            }
        }
        let Value::Intent(id) = b.allocate_intent()? else {
            return Err(Bad);
        };
        b.intents[usize::from(id)] = Some(Draft::Chooser(source));
        Ok(Value::Intent(id))
    }

    pub(super) fn edit_send(
        &self,
        p: &Program,
        b: &mut Budget,
        id: u8,
        op: Navigation,
        args: &[Value],
    ) -> Result<()> {
        use Navigation::*;
        let request = b.outgoing(id)?;
        let addressed = request.named || request.data;
        let has_text = request.typed || request.text.is_some();
        let mut text = None;
        match (op, args) {
            (SetType, [_, mime]) if !addressed => {
                let mime = mime.string_ref(p, self)?;
                b.charge(mime.len())?;
                if mime != PLAIN {
                    return Err(Bad);
                }
            }
            (PutText | PutSequence, [_, key, value]) if !addressed => {
                let key = key.string_ref(p, self)?;
                b.charge(key.len())?;
                if key != EXTRA_TEXT {
                    return Err(Bad);
                }
                let value = if op == PutSequence {
                    b.sequence(self, *value)?
                } else {
                    *value
                };
                let line = value.string_ref(p, self)?;
                b.charge(line.len())?;
                if line.trim().is_empty() || !preferences::plain(&line) {
                    return Err(Bad);
                }
                text = Some(ShareText(Arc::from(line.as_ref())));
            }
            (SetClassName, [_, package, component]) if !has_text => {
                let package = package.string_ref(p, self)?;
                let component = component.string_ref(p, self)?;
                b.charge(package.len() + component.len())?;
                if !crate::valid_id(&package)
                    || component.len() > 192
                    || !component.contains('.')
                    || !component.split('.').all(crate::segment)
                {
                    return Err(Bad);
                }
            }
            (SetData, [_, uri]) if !has_text => {
                b.uri(*uri)?;
            }
            _ => return Err(Bad),
        }
        let Some(Some(Draft::Send(request))) = b.intents.get_mut(usize::from(id)) else {
            return Err(Bad);
        };
        match op {
            SetType => request.typed = true,
            PutText | PutSequence => request.text = text,
            SetClassName => request.named = true,
            SetData => request.data = true,
            _ => return Err(Bad),
        }
        Ok(())
    }

    pub(super) fn authorize_share(&self, b: &mut Budget) -> Result<()> {
        if !b.gesture
            || !self.intent.can_share()
            || !self.web.request.url.is_empty()
            || self.web.confirming.is_some()
            || b.transfer.is_some()
            || b.selected
            || b.watching
            || b.configuration.is_some()
        {
            return Err(Bad);
        }
        b.gesture = false;
        Ok(())
    }
}
