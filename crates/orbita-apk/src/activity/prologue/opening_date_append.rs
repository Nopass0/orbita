//! Calls on the parser's builder only. Keep all UTF-16 code units,
//! including surrogate pairs appended as two independent chars, until
//! the application requests toString().
use super::*;

pub(super) const MAX_UNITS: usize = 512;
pub(super) struct Builder<'a> {
    pub(super) body: &'a Inherited,
    pub(super) app: usize,
    pub(super) receiver: Value,
    pub(super) units: Vec<u16>,
    pub(super) entered: Vec<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct Fields {
    pub(super) current: Selected,
    pub(super) text: Value,
    pub(super) next: Option<Selected>,
}
impl Fields {
    fn literal(self, actor: Value) -> Result<Value> {
        for selected in [Some(self.current), self.next].into_iter().flatten() {
            if selected.receiver == actor
                && let Some((_, text)) = selected.copy
            {
                return Ok(text);
            }
        }
        Err(Bad)
    }
}

impl Builder<'_> {
    fn append(&mut self, units: impl Iterator<Item = u16>) -> Result<()> {
        for unit in units {
            if self.units.len() >= MAX_UNITS {
                return Err(Error::Budget);
            }
            self.units.push(unit);
        }
        Ok(())
    }
    pub(super) fn emit(
        &mut self,
        host: &mut Formatting,
        event: &mut Event<'_>,
        data: Fields,
    ) -> Result<bool> {
        let binding = self
            .body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let emit = binding.emit.as_ref().ok_or(Bad)?;
        let entry = match data.current.receiver {
            Value::ParserStrategy(_) => emit.number.id,
            Value::ParserCopy(_) => emit.quote.id,
            _ => return Err(Bad),
        };
        let args = [data.current.receiver, Value::DateParser, self.receiver];
        let result = self.execute(host, event, data, entry, &args, 0)?;
        match result {
            Value::Int(0) => Ok(false),
            Value::Int(1) => Ok(true),
            _ => Err(Bad),
        }
    }
    // There are two call chains. One reaches isNumber via the parser,
    // the other reaches escapeRegex via a synthetic static forwarder.
    fn execute(
        &mut self,
        host: &mut Formatting,
        event: &mut Event<'_>,
        data: Fields,
        method: u16,
        arguments: &[Value],
        depth: u8,
    ) -> Result<Value> {
        if depth > 2 || self.entered.len() >= MAX_TOKENS * 8 {
            return Err(Error::Budget);
        }
        let binding = self
            .body
            .delivery
            .activation
            .as_ref()
            .and_then(|p| p.parsing())
            .ok_or(Bad)?;
        let token = binding.tokenizer.as_ref().ok_or(Bad)?;
        let selector = binding.selector.as_ref().ok_or(Bad)?;
        let emit = binding.emit.as_ref().ok_or(Bad)?;
        let key = (usize::from(binding.file) << 16) | usize::from(method);
        if !emit.keys(binding.file).contains(&key) {
            return Err(Bad);
        }
        let mut active = event.enter_linked(self.body, self.app, key, arguments)?;
        self.entered.push(key);
        host.entered.push(key);
        loop {
            match host.step(event, &mut active)? {
                Op::Startup(StartupOp::ReadMember {
                    dst,
                    receiver,
                    field,
                }) => {
                    let actor = active.frame.get(receiver)?;
                    let value = if actor == Value::DateParser && field == token.next {
                        data.next.map_or(Value::Int(0), |v| v.receiver)
                    } else if actor == Value::DateParser && field == token.current {
                        data.text
                    } else if field == selector.member {
                        data.literal(actor)?
                    } else {
                        return Err(Bad);
                    };
                    active.frame.put(dst, value);
                }
                Op::Label(dst, index) => {
                    emit.labels.get(usize::from(index)).ok_or(Bad)?;
                    active.frame.put(dst, Value::ParserLiteral(index));
                }
                Op::Invoke {
                    target: Call::Local(id),
                    argc,
                    args,
                } => {
                    let mut v = [Value::Int(0); 3];
                    let values = v.get_mut(..usize::from(argc)).ok_or(Bad)?;
                    for (place, reg) in values.iter_mut().zip(args) {
                        *place = active.frame.get(reg)?;
                    }
                    let result = match &*values {
                        [Value::DateParser]
                            if id == usize::from(emit.next.id)
                                || id == usize::from(emit.width.id) =>
                        {
                            self.execute(host, event, data, id as u16, values, depth + 1)?
                        }
                        [receiver] if id == emit.is_number => {
                            let next = data.next.ok_or(Bad)?;
                            if *receiver != next.receiver {
                                return Err(Bad);
                            }
                            let id = match receiver {
                                Value::ParserStrategy(_) => emit.numeric.id,
                                Value::ParserCopy(_) => emit.digit.id,
                                _ => return Err(Bad),
                            };
                            self.execute(host, event, data, id, values, depth + 1)?
                        }
                        [Value::Int(unit)] if id == emit.is_digit => {
                            let c = u16::try_from(*unit).map_err(|_| Bad)?;
                            Value::Int(i32::from(crate::activity::chars::is_digit(i32::from(c))))
                        }
                        [source] if id == selector.length => {
                            let raw = event.early.as_ref().ok_or(Bad)?.generated_string(*source)?;
                            Value::Int(raw.encode_utf16().count() as i32)
                        }
                        [source, Value::Int(position)] if id == selector.char_at => {
                            let raw = event.early.as_ref().ok_or(Bad)?.generated_string(*source)?;
                            let unit = raw
                                .encode_utf16()
                                .nth(usize::try_from(*position).map_err(|_| Bad)?)
                                .ok_or(Bad)?;
                            Value::Int(i32::from(unit))
                        }
                        [target, Value::ParserLiteral(handle)]
                            if *target == self.receiver && id == emit.append =>
                        {
                            let text = &emit.labels.get(usize::from(*handle)).ok_or(Bad)?.1;
                            self.append(text.encode_utf16())?;
                            continue;
                        }
                        [target, Value::Int(n)]
                            if *target == self.receiver && id == emit.append_int =>
                        {
                            self.append(alloc::format!("{n}").encode_utf16())?;
                            continue;
                        }
                        [target, Value::Int(n)]
                            if *target == self.receiver && id == emit.append_char =>
                        {
                            self.append(core::iter::once(u16::try_from(*n).map_err(|_| Bad)?))?;
                            continue;
                        }
                        [target, source, Value::Int(1)]
                            if *target == self.receiver
                                && (id == usize::from(emit.forward.id)
                                    || id == usize::from(emit.escape.id)) =>
                        {
                            if *source != data.literal(data.current.receiver)? {
                                return Err(Bad);
                            }
                            let out =
                                self.execute(host, event, data, id as u16, values, depth + 1)?;
                            if out != self.receiver {
                                return Err(Bad);
                            }
                            if id == usize::from(emit.forward.id) {
                                continue;
                            }
                            out
                        }
                        _ => return Err(Bad),
                    };
                    host.deliver(event, &mut active, result)?;
                }
                Op::Return(Some(reg)) => return active.frame.get(reg),
                _ => return Err(Bad),
            }
        }
    }
}
