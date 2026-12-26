//! An immutable, flat payload crosses each Activity boundary. Bundle identity
//! exists only during this callback. No API here can transfer VM references,
//! permissions, camera data, files, clipboard history or browser state.
use super::*;
use crate::dex::BundleOp;

const MAX_BUNDLES: usize = 8;

pub(super) fn insert(values: &mut Values, key: String, value: Option<Scalar>) -> Result<()> {
    if values.len() >= MAX_EXTRAS && !values.contains_key(&key) {
        return Err(Error::Budget);
    }
    values.insert(key, value);
    Ok(())
}

fn merge(values: &mut Values, more: Values) -> Result<()> {
    let additional = more.keys().filter(|key| !values.contains_key(*key)).count();
    if values.len() + additional > MAX_EXTRAS {
        return Err(Error::Budget);
    }
    values.extend(more);
    Ok(())
}

impl Budget {
    pub(in crate::activity) fn allocate_bundle(&mut self, values: Option<Values>) -> Result<Value> {
        if self.bundles.len() >= MAX_BUNDLES {
            return Err(Error::Budget);
        }
        let index = self.bundles.len() as u8;
        self.bundles.push(values);
        Ok(Value::Bundle(index))
    }

    pub(super) fn local_intent(&mut self, id: u8) -> Result<&mut Intent> {
        match self
            .intents
            .get_mut(usize::from(id))
            .and_then(Option::as_mut)
        {
            Some(Draft::Local(intent)) => Ok(intent),
            _ => Err(Bad),
        }
    }

    fn values(&mut self, index: u8) -> Result<&mut Values> {
        self.bundles
            .get_mut(usize::from(index))
            .and_then(Option::as_mut)
            .ok_or(Bad)
    }

    fn copied_values(&mut self, source: Value) -> Result<Values> {
        let Value::Bundle(index) = source else {
            return Err(Bad);
        };
        let values = self.values(index)?.clone();
        self.charge_values(&values)?;
        Ok(values)
    }

    fn charge_values(&mut self, values: &Values) -> Result<()> {
        let bytes = values
            .iter()
            .map(|(k, v)| k.len() + v.as_ref().map_or(1, Scalar::size))
            .sum();
        self.charge(bytes)
    }
}

impl State {
    pub(super) fn intent_for<'a>(&'a self, receiver: Value, b: &'a Budget) -> Result<&'a Intent> {
        match receiver {
            Value::CurrentIntent => Ok(&self.intent),
            Value::Intent(id) => match b.intents.get(usize::from(id)).and_then(Option::as_ref) {
                Some(Draft::Local(intent)) => Ok(intent),
                _ => Err(Bad),
            },
            _ => Err(Bad),
        }
    }

    pub(in crate::activity) fn intent_extras(
        &self,
        receiver: Value,
        b: &mut Budget,
    ) -> Result<Value> {
        let values = if let Value::BatterySnapshot(sample) = receiver {
            let mut map = Values::new();
            map.insert("present".into(), Some(Scalar::Flag(sample.is_some())));
            if sample.is_some() {
                for name in ["status", "level", "scale"] {
                    let value =
                        power::extra(sample, Navigation::ReadInt, name, Some(Value::Int(-1)))?;
                    map.insert(name.into(), Some(Scalar::Integer(value.int()?)));
                }
            }
            map
        } else {
            let Some(values) = &self.intent_for(receiver, b)?.extras else {
                return Ok(Value::Int(0));
            };
            values.clone()
        };
        b.charge_values(&values)?;
        b.allocate_bundle(Some(values))
    }

    fn intent_clip(&mut self, receiver: Value, b: &mut Budget) -> Result<Value> {
        let intent = self.intent_for(receiver, b)?;
        if !intent.incoming_text {
            return Ok(Value::Int(0));
        }
        let text = match intent
            .extras
            .as_ref()
            .and_then(|values| values.get("android.intent.extra.TEXT"))
        {
            Some(Some(Scalar::Text(s))) => s.clone(),
            _ => return Err(Bad),
        };
        if b.clips.len() >= platform::ARRAY_COUNT {
            return Err(Error::Budget);
        }
        b.charge(text.len())?;
        let value = self.keep_text(&text, &mut b.live)?;
        let id = b.clips.len() as u8;
        b.clips.push(value);
        Ok(Value::Clip(id))
    }

    pub(super) fn bundle_call(
        &mut self,
        p: &Program,
        op: BundleOp,
        args: &[Value],
        b: &mut Budget,
    ) -> Result<Option<Value>> {
        use BundleOp::*;
        use Value::{Bundle, Int};
        let result = match (op, args) {
            (ReadClip, [receiver]) => self.intent_clip(*receiver, b)?,
            (RemoveExtra, [Value::Intent(i), key]) => {
                let key = self.name(p, *key, b)?;
                let intent = b.local_intent(*i)?;
                if let Some(values) = intent.extras.as_mut() {
                    values.remove(&key);
                    if values.is_empty() {
                        intent.extras = None;
                    }
                }
                return Ok(None);
            }
            (PutExtras | ReplaceExtras, [receiver @ Value::Intent(i), source]) => {
                if op == ReplaceExtras && *source == Int(0) {
                    b.local_intent(*i)?.extras = None;
                } else {
                    let values = b.copied_values(*source)?;
                    let intent = b.local_intent(*i)?;
                    if op == ReplaceExtras {
                        intent.extras = Some(values);
                    } else {
                        merge(intent.extras.get_or_insert_with(Values::new), values)?;
                    }
                }
                *receiver
            }
            (Init, [Bundle(i)]) | (Capacity, [Bundle(i), Int(0..)]) | (Copy, [Bundle(i), _]) => {
                // Capacity is a hint only. Never allocate based on an APK argument.
                let values = if op == Copy {
                    b.copied_values(args[1])?
                } else {
                    Values::new()
                };
                let slot = b.bundles.get_mut(usize::from(*i)).ok_or(Bad)?;
                if slot.is_some() {
                    return Err(Bad);
                }
                *slot = Some(values);
                return Ok(None);
            }
            (Clear, [Bundle(i)]) => {
                b.values(*i)?.clear();
                return Ok(None);
            }
            (Size, [Bundle(i)]) => Int(b.values(*i)?.len() as i32),
            (Empty, [Bundle(i)]) => Int(i32::from(b.values(*i)?.is_empty())),
            (Merge, [Bundle(i), source]) => {
                let more = b.copied_values(*source)?;
                merge(b.values(*i)?, more)?;
                return Ok(None);
            }
            (Remove | Contains, [Bundle(i), key]) => {
                let key = self.name(p, *key, b)?;
                if op == Remove {
                    b.values(*i)?.remove(&key);
                    return Ok(None);
                }
                Int(i32::from(b.values(*i)?.contains_key(&key)))
            }
            (PutText | PutInt | PutFlag, [Bundle(i), key, v]) => {
                let key = self.name(p, *key, b)?;
                let value = match (op, *v) {
                    (PutInt, Int(n)) => Some(Scalar::Integer(n)),
                    (PutFlag, Int(n @ (0 | 1))) => Some(Scalar::Flag(n != 0)),
                    (PutText, Int(0)) => None,
                    (PutText, text) if text.matches(Field::String) => {
                        let value = text.text(p, self)?;
                        if !preferences::plain(&value) {
                            return Err(Error::Limit);
                        }
                        b.charge(value.len())?;
                        Some(Scalar::Text(value))
                    }
                    _ => return Err(Bad),
                };
                insert(b.values(*i)?, key, value)?;
                return Ok(None);
            }
            (ReadInt | ReadText | ReadFlag, [Bundle(i), key, tail @ ..]) if tail.len() <= 1 => {
                let key = self.name(p, *key, b)?;
                let fallback = tail.first().copied().unwrap_or(Int(0));
                match (op, fallback) {
                    (ReadInt, Int(_)) | (ReadFlag, Int(0 | 1)) => (),
                    (ReadText, value) if value.matches(Field::String) => (),
                    _ => return Err(Bad),
                }
                match (op, b.values(*i)?.get(&key).and_then(Option::as_ref)) {
                    (ReadInt, Some(Scalar::Integer(n))) => Int(*n),
                    (ReadFlag, Some(Scalar::Flag(v))) => Int(i32::from(*v)),
                    (ReadText, Some(Scalar::Text(value))) => {
                        let value = value.clone();
                        b.charge(value.len())?;
                        self.keep_text(&value, &mut b.live)?
                    }
                    _ => fallback,
                }
            }
            _ => return Err(Bad),
        };
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests;
