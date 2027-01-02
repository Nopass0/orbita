//! Run the linked key override against the array populated by its caller.
//! Each element is dispatched using its actual native service identity.
use super::*;

fn text_hash(text: &str, initial: i32) -> i32 {
    text.encode_utf16().fold(initial, |hash, word| {
        hash.wrapping_mul(31).wrapping_add(i32::from(word))
    })
}

#[derive(PartialEq, Eq)]
pub(super) struct Hashed {
    parts: [i32; 3],
    pub(super) value: i32,
    spread: usize,
}
impl Hashed {
    pub(super) fn validate(&self, body: &Inherited) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        if self.spread != plan.search().ok_or(Bad)?.spread || plan.key_hash().is_none() {
            return Err(Bad);
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let hash = plan.key_hash().ok_or(Bad)?;
        let field = plan.dispatch.as_ref().ok_or(Bad)?.hash_field;
        writeln!(out,"APK prologue key_hash returned={}/{} field={} invoke={} elements={},{},{} result={} {}={}/{}",
            hash.file,hash.method.id,field,hash.element,self.parts[0],self.parts[1],self.parts[2],self.value,
            if plan.spread_key().is_some(){"invoking"}else{"waiting"},plan.search().ok_or(Bad)?.file,self.spread).map_err(|_|Bad)
    }
}

impl Formatting {
    fn element_hash(&self, event: &Event<'_>, value: Value) -> Result<i32> {
        let runtime = event.early.as_ref().ok_or(Bad)?;
        // String.hashCode is defined over UTF-16. Orbita's platform
        // objects use their stable equality keys, never process addresses.
        match value {
            Value::NewString(_) => Ok(text_hash(runtime.generated_string(value)?, 0)),
            Value::DefaultTimeZone => Ok(text_hash(&self.zone.ok_or(Bad)?.1.id(), 0)),
            Value::Instance(_) => {
                let (language, country) = runtime.locale_parts(value)?;
                Ok(text_hash(country, text_hash(language, 0)))
            }
            _ => Err(Bad),
        }
    }

    pub(super) fn hash_key(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        get: &mut linked::Active<'_>,
    ) -> Result<Hashed> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let map = plan.search().ok_or(Bad)?;
        let hash = plan.key_hash().ok_or(Bad)?;
        let (id, receiver) = self.hash.ok_or(Bad)?;
        if id != map.hash
            || receiver != Value::FormatKey(self.slot)
            || self.returned != Some(link.keys()[2])
        {
            return Err(Bad);
        }
        let mut active = event.enter_linked(body, app, hash.key(), &[receiver])?;
        self.entered.push(hash.key());
        let mut parts = self.computed.as_ref().map_or([0; 3], |h| h.parts);
        let mut count = 0;
        // A repeated call reads the same key's cached field. The original
        // branch decides whether its array needs to be traversed again.
        let mut stored = self.computed.as_ref().map(|h| h.value).filter(|&v| v != 0);
        let value = loop {
            let op = self.step(event, &mut active)?;
            let frame = &mut active.frame;
            match op {
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver: reg,
                    field,
                }) if frame.get(reg)? == receiver => {
                    let value = if field == link.hash_field {
                        Value::Int(stored.unwrap_or_default())
                    } else {
                        let (member, value) = self.member.ok_or(Bad)?;
                        if field != member || value != Value::FormatKeyArray(self.slot) {
                            return Err(Bad);
                        }
                        value
                    };
                    frame.put(dst, value);
                }
                Op::ArrayLength(dst, src)
                    if frame.get(src)? == Value::FormatKeyArray(self.slot) =>
                {
                    frame.put(dst, Value::Int(self.array.len() as i32));
                }
                Op::GetObject(dst, src, idx)
                    if frame.get(src)? == Value::FormatKeyArray(self.slot) =>
                {
                    let Value::Int(index) = frame.get(idx)? else {
                        return Err(Bad);
                    };
                    let index = usize::try_from(index).map_err(|_| Bad)?;
                    if index != count {
                        return Err(Bad);
                    }
                    let value = self.array.get(index).copied().flatten().ok_or(Bad)?;
                    frame.put(dst, value);
                }
                Op::Invoke {
                    target: Call::Local(id),
                    args,
                    argc: 1,
                } if id == hash.element => {
                    let value = frame.get(args[0])?;
                    if self.array.get(count) != Some(&Some(value)) {
                        return Err(Bad);
                    }
                    let code = self.element_hash(event, value)?;
                    parts[count] = code;
                    count += 1;
                    frame.result = Some(Value::Int(code));
                }
                Op::Result(dst) => {
                    let value = frame.result.take().ok_or(Bad)?;
                    frame.put(dst, value);
                }
                Op::Field {
                    actor,
                    register,
                    field,
                    store: true,
                } if field == link.hash_field
                    && frame.get(actor)? == receiver
                    && count == parts.len()
                    && stored.is_none() =>
                {
                    let Value::Int(result) = frame.get(register)? else {
                        return Err(Bad);
                    };
                    stored = Some(result);
                }
                Op::Return(Some(reg)) => {
                    let Value::Int(result) = frame.get(reg)? else {
                        return Err(Bad);
                    };
                    if Some(result) != stored {
                        return Err(Bad);
                    }
                    break result;
                }
                _ => return Err(Bad),
            }
        };
        get.frame.result = Some(Value::Int(value));
        let Op::Result(dst) = self.step(event, get)? else {
            return Err(Bad);
        };
        let result = get.frame.result.take().ok_or(Bad)?;
        get.frame.put(dst, result);
        let Op::Invoke {
            target: Call::Local(spread),
            args,
            argc: 1,
        } = self.step(event, get)?
        else {
            return Err(Bad);
        };
        if spread != map.spread || get.frame.get(args[0])? != result {
            return Err(Bad);
        }
        Ok(Hashed {
            parts,
            value,
            spread,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::text_hash;
    #[test]
    fn java_text_hash_uses_utf16_and_wraps_on_overflow() {
        assert_eq!(text_hash("", 0), 0);
        assert_eq!(text_hash("abc", 0), 96354);
        assert_eq!(text_hash("😀", 0), 0xd83d * 31 + 0xde00);
        assert_eq!(text_hash("US", text_hash("en", 0)), text_hash("enUS", 0));
        assert_eq!(text_hash("dd_MM_yyyy_HH_mm_ss.SSS", 0), -1_552_315_004);
    }
}
