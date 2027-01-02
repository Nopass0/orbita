//! Event-local, immutable java.net.URI values. Unlike android.net.Uri,
//! these objects never convey an Intent, a permission or a resource handle.
use super::*;
use crate::dex::{JavaUriComponent as Component, JavaUriOp};
use parser::Uri;

mod ordering;
mod parser;
mod paths;
#[cfg(test)]
mod tests;

const HANDLES: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Failure {
    Syntax,
    Runtime(Error),
}

impl Failure {
    pub(super) fn uncaught(self) -> Error {
        match self {
            Self::Syntax => Bad,
            Self::Runtime(error) => error,
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Runtime(error)
    }
}

#[derive(Default)]
pub(super) struct Handles(Vec<Slot>);

enum Slot {
    New,
    Failed,
    Ready(Uri),
}

impl Handles {
    pub(super) fn allocate(&mut self) -> Result<Value> {
        if self.0.len() >= HANDLES {
            return Err(Error::Budget);
        }
        let id = self.0.len() as u8;
        self.0.push(Slot::New);
        Ok(Value::JavaUri(id))
    }

    fn push(&mut self, uri: Uri) -> Result<Value> {
        let id = self.0.len();
        if id >= HANDLES {
            return Err(Error::Budget);
        }
        self.0.push(Slot::Ready(uri));
        Ok(Value::JavaUri(id as u8))
    }

    fn ready(&self, id: u8) -> Result<&Uri> {
        match self.0.get(usize::from(id)) {
            Some(Slot::Ready(value)) => Ok(value),
            _ => Err(Bad),
        }
    }
}

impl State {
    pub(super) fn java_uri_call(
        &mut self,
        p: &Program,
        op: JavaUriOp,
        args: &[Value],
        b: &mut Budget,
    ) -> core::result::Result<Option<Value>, Failure> {
        use JavaUriOp::*;
        use Value::{Int, JavaUri};
        if matches!(op, Init | Create) {
            let (id, input) = match (op, args) {
                (Init, [JavaUri(id), input]) => (*id, input),
                (Create, [input]) => {
                    let JavaUri(id) = b.java_uris.allocate()? else {
                        return Err(Bad.into());
                    };
                    (id, input)
                }
                _ => return Err(Bad.into()),
            };
            let text = input.string_ref(p, self)?;
            if text.len() > parser::MAX_BYTES {
                return Err(Error::Budget.into());
            }
            b.charge(text.len())?;
            let slot = b.java_uris.0.get_mut(usize::from(id)).ok_or(Bad)?;
            if !matches!(slot, Slot::New) {
                return Err(Bad.into());
            }
            // Constructors consume their receiver even on a checked failure.
            *slot = Slot::Failed;
            let uri = Uri::parse(&text).map_err(|_| match op {
                // URI.create wraps URISyntaxException in IllegalArgumentException.
                Create => Failure::Runtime(Bad),
                _ => Failure::Syntax,
            })?;
            *slot = Slot::Ready(uri);
            return Ok((op == Create).then_some(JavaUri(id)));
        }
        if matches!(op, Normalize | Resolve | ResolveText | Relativize) {
            return self
                .uri_transform(p, op, args, b)
                .map(Some)
                .map_err(Failure::Runtime);
        }
        if matches!(op, Compare | Equals | Hash) {
            return self
                .uri_comparison(op, args, b)
                .map(Some)
                .map_err(Failure::Runtime);
        }
        let [JavaUri(id)] = args else {
            return Err(Bad.into());
        };
        let uri = b.java_uris.ready(*id)?;
        Ok(Some(match op {
            IsAbsolute => Int(i32::from(uri.absolute())),
            IsOpaque => Int(i32::from(uri.opaque())),
            Port => Int(uri.port()),
            ParseServer if uri.server() => JavaUri(*id),
            ParseServer => return Err(Failure::Syntax),
            Text(component, decode) => {
                let Some(raw) = uri.raw(component) else {
                    return Ok(Some(Int(0)));
                };
                // Charge the input before decoding, including repeated reads.
                b.text_bytes = b.text_bytes.checked_sub(raw.len()).ok_or(Error::Budget)?;
                if decode {
                    self.keep_text(&parser::decode(raw, component), &mut b.live)?
                } else {
                    self.keep_text(raw, &mut b.live)?
                }
            }
            Init | Create | Normalize | Resolve | ResolveText | Relativize | Hash | Equals
            | Compare => {
                return Err(Bad.into());
            }
        }))
    }

    fn uri_comparison(&self, op: JavaUriOp, args: &[Value], b: &mut Budget) -> Result<Value> {
        use JavaUriOp::*;
        use Value::{Int, JavaUri};
        let [JavaUri(id), rest @ ..] = args else {
            return Err(Bad);
        };
        let first = b.java_uris.ready(*id)?;
        let mut cost = first.weight();
        let value = match (op, rest) {
            (Hash, []) => first.java_hash(),
            (Equals | Compare, [JavaUri(second)]) => {
                let second = b.java_uris.ready(*second)?;
                cost += second.weight();
                let delta = first.compare(second);
                if op == Equals {
                    i32::from(delta == 0)
                } else {
                    delta
                }
            }
            (Equals, [Int(0)]) => 0,
            (Equals, [value])
                if value.matches(Field::String)
                    || matches!(value, Value::This | Value::Integer(_)) =>
            {
                0
            }
            _ => return Err(Bad),
        };
        b.charge(cost)?;
        Ok(Int(value))
    }

    fn uri_transform(
        &self,
        p: &Program,
        op: JavaUriOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Value> {
        use JavaUriOp::*;
        use paths::Selection;
        let [Value::JavaUri(base), rest @ ..] = args else {
            return Err(Bad);
        };
        let uri = b.java_uris.ready(*base)?;
        let mut cost = uri.weight();
        let mut parsed = None;
        let selected = match (op, rest) {
            (Normalize, []) => uri.normalize(),
            (Resolve | Relativize, [Value::JavaUri(id)]) => {
                let other = b.java_uris.ready(*id)?;
                cost += other.weight();
                if op == Resolve {
                    uri.resolve(other)
                } else {
                    uri.relativize(other)
                }
            }
            (ResolveText, [value]) => {
                let text = value.string_ref(p, self)?;
                if text.len() > parser::MAX_BYTES {
                    return Err(Error::Budget);
                }
                cost += text.len();
                // resolve(String) first invokes URI.create, whose syntax
                // errors are unchecked. They cannot enter a checked catch.
                let other = Uri::parse(&text).map_err(|_| Bad)?;
                let result = uri.resolve(&other);
                parsed = Some(other);
                result
            }
            _ => return Err(Bad),
        }
        .ok_or(Error::Budget)?;
        b.charge(cost)?;
        match selected {
            Selection::Base => Ok(Value::JavaUri(*base)),
            Selection::Other => match parsed {
                Some(value) => b.java_uris.push(value),
                None => rest.first().copied().ok_or(Bad),
            },
            Selection::New(value) => {
                b.charge(value.weight())?;
                b.java_uris.push(value)
            }
        }
    }
}
