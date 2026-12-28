//! A copied VIEW and a BROWSABLE request may only open web links. Keep
//! that restriction across later setters, including on an empty Intent.
use super::*;

pub(super) const BROWSABLE: &str = "android.intent.category.BROWSABLE";

pub(super) fn link(url: &str) -> bool {
    !url.contains('#') && web::http_address(url, uri::LIMIT)
}

#[derive(Clone, Copy)]
pub(in crate::activity) enum WebScope {
    Plain,
    ArchiveHint,
    Link,
}

impl WebScope {
    pub(super) fn link_only(self, url: Option<&str>) -> Result<Self> {
        if matches!(self, Self::ArchiveHint) || url.is_some_and(|u| !link(u)) {
            return Err(Bad);
        }
        Ok(Self::Link)
    }

    pub(super) fn with_data(self, url: &str, typed: bool) -> Result<Self> {
        match (self, typed) {
            (Self::Link, true) => Err(Bad),
            (Self::Link, false) => self.link_only(Some(url)),
            (_, true) => Ok(Self::ArchiveHint),
            // Intent.setData clears a previous type.
            (_, false) => Ok(Self::Plain),
        }
    }
}

impl Budget {
    pub(super) fn copy_intent(&mut self, args: &[Value]) -> Result<()> {
        let [Value::Intent(to), Value::Intent(from)] = args else {
            return Err(Bad);
        };
        let source = self
            .intents
            .get(usize::from(*from))
            .and_then(Option::as_ref);
        let copy = match source {
            Some(Draft::Files(files)) => Draft::Files(*files),
            Some(Draft::Web { view, data, scope }) => Draft::Web {
                view: *view,
                scope: scope.link_only(data.as_deref())?,
                data: data.clone(),
            },
            Some(Draft::Send(send)) => Draft::Send(send.copy_plain()?),
            // No transfer of grants, components, chooser references or
            // uninitialized objects across constructor calls.
            _ => return Err(Bad),
        };
        let slot = self.intents.get_mut(usize::from(*to)).ok_or(Bad)?;
        if slot.is_some() {
            return Err(Bad);
        }
        *slot = Some(copy);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
