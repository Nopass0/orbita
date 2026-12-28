//! Resolve Android's one-level chooser only inside the current callback.
//! The wrapper retains the original target kind and a bounded table index.
//! On launch, revalidate the current payload and apply the same policy as
//! the direct intent. A chooser never authorizes the operation itself.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Share,
    Link,
    Media,
    Camera,
}

pub(in crate::activity) struct Chooser {
    source: u8,
    kind: Kind,
}

impl Draft {
    fn chooser_kind(&self) -> Result<Kind> {
        match self {
            Self::Send(share) => {
                share.payload()?;
                Ok(Kind::Share)
            }
            Self::Web {
                view: true,
                data: Some(url),
            } if !url.contains('#') && web::http_address(url, uri::LIMIT) => Ok(Kind::Link),
            Self::Media(Some(mime)) if *mime != APK_MIME && content::requested(mime).is_ok() => {
                Ok(Kind::Media)
            }
            Self::Capture => Ok(Kind::Camera),
            // No nested chooser, component, archive, file manager or
            // incomplete request can serve as a launch target.
            _ => Err(Bad),
        }
    }
}

impl Budget {
    fn draft(&self, id: u8) -> Result<&Draft> {
        self.intents
            .get(usize::from(id))
            .and_then(Option::as_ref)
            .ok_or(Bad)
    }

    pub(in crate::activity) fn launch_target(&self, id: u8) -> Result<&Draft> {
        let draft = self.draft(id)?;
        let Draft::Chooser(wrapper) = draft else {
            return Ok(draft);
        };
        if !self.has_foreground_gesture() {
            return Err(Bad);
        }
        let source = self.draft(wrapper.source)?;
        if source.chooser_kind()? != wrapper.kind {
            return Err(Bad);
        }
        Ok(source)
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
        let kind = b.draft(source)?.chooser_kind()?;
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
        b.intents[usize::from(id)] = Some(Draft::Chooser(Chooser { source, kind }));
        Ok(Value::Intent(id))
    }
}

#[cfg(test)]
mod tests;
