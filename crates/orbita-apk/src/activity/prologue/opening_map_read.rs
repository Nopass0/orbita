//! The shortcut for a null table must end after the first allocation.
//! Serve the signed array-length, volatile read, node traversal and
//! equality calls against the original receiver on subsequent lookups.
use super::*;

fn same_arrays(
    runtime: &early::Runtime,
    one: &[Option<Value>; 3],
    two: &[Option<Value>; 3],
) -> Result<bool> {
    let [Some(a), Some(Value::DefaultTimeZone), Some(x)] = *one else {
        return Err(Bad);
    };
    let [Some(b), Some(Value::DefaultTimeZone), Some(y)] = *two else {
        return Err(Bad);
    };
    let first = runtime.generated_string(a)?;
    let second = runtime.generated_string(b)?;
    let l = runtime.locale_parts(x)?;
    let r = runtime.locale_parts(y)?;
    Ok(first == second && l == r)
}

impl Access<'_> {
    pub(super) fn index(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        table: &Table,
        hash: i32,
    ) -> Result<usize> {
        let Op::ArrayLength(dst, src) = run.step(event, caller)? else {
            return Err(Bad);
        };
        if caller.frame.get(src)? != TABLE {
            return Err(Bad);
        }
        caller.frame.put(dst, Value::Int(table.capacity()? as i32));
        table.index(hash)
    }

    fn field(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        entry: Node,
        index: usize,
    ) -> Result<Value> {
        let plan = self.body.delivery.activation.as_ref().ok_or(Bad)?;
        let id = *plan.write().ok_or(Bad)?.node_fields.get(index).ok_or(Bad)?;
        let Op::Startup(StartupOp::ReadMember {
            dst,
            receiver,
            field,
        }) = run.step(event, active)?
        else {
            return Err(Bad);
        };
        if field != id || active.frame.get(receiver)? != entry.reference() {
            return Err(Bad);
        }
        let result = *entry.fields.get(index).ok_or(Bad)?;
        active.frame.put(dst, result);
        Ok(result)
    }

    fn equal(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        prior: Value,
    ) -> Result<bool> {
        let plan = self.body.delivery.activation.as_ref().ok_or(Bad)?;
        let dispatch = plan.dispatch.as_ref().ok_or(Bad)?;
        let get = plan.search().ok_or(Bad)?;
        let binding = plan.key_hash().and_then(|p| p.equal.as_ref()).ok_or(Bad)?;
        let previous = self.prior.ok_or(Bad)?;
        let current = Value::FormatKey(run.slot);
        if prior != Value::FormatKey(previous.slot) || current == prior || !run.same_zone(previous)
        {
            return Err(Bad);
        }
        let key = plan.equality().ok_or(Bad)?;
        run.call_exact(event, caller, get.equals, [current, prior])?;
        let mut active = event.enter_linked(self.body, self.app, key, &[current, prior])?;
        run.entered.push(key);
        let mut args = [NULL; 2];
        for (i, (object, stored)) in [(current, run.member), (prior, previous.member)]
            .into_iter()
            .enumerate()
        {
            if i == 1 {
                run.checked_cast(event, &mut active, prior, binding.owner)?;
            }
            let Op::Startup(StartupOp::ReadMember {
                dst,
                receiver,
                field,
            }) = run.step(event, &mut active)?
            else {
                return Err(Bad);
            };
            let (id, array) = stored.ok_or(Bad)?;
            if field != dispatch.keys_field || id != field || active.frame.get(receiver)? != object
            {
                return Err(Bad);
            }
            active.frame.put(dst, array);
            args[i] = array;
        }
        run.call_exact(event, &mut active, binding.arrays, args)?;
        let same = same_arrays(
            event.early.as_ref().ok_or(Bad)?,
            &run.array,
            &previous.array,
        )?;
        let value = Value::Int(i32::from(same));
        run.deliver(event, &mut active, value)?;
        let result = run.returned_value(event, &mut active, value)?;
        run.deliver(event, caller, result)?;
        Ok(same)
    }

    fn matches(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        entry: Node,
        hash: i32,
    ) -> Result<bool> {
        if self.field(run, event, caller, entry, 0)? != Value::Int(hash) {
            return Ok(false);
        }
        let key = self.field(run, event, caller, entry, 1)?;
        if key == Value::FormatKey(run.slot) {
            return Ok(true);
        }
        self.equal(run, event, caller, key)
    }

    // A node shares its monitor only with this private map. Dropping
    // the guard also releases it if a checked call fails mid-branch.
    pub(super) fn collide(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        table: &Table,
        head: Value,
        values: [Value; 4],
    ) -> Result<(Node, i32)> {
        let Value::Int(hash) = values[0] else {
            return Err(Bad);
        };
        let index = table.index(hash)?;
        self.field(run, event, caller, table.get(head)?, 0)?;
        let Op::Monitor {
            enter: true,
            register,
        } = run.step(event, caller)?
        else {
            return Err(Bad);
        };
        if caller.frame.get(register)? != head {
            return Err(Bad);
        }
        let lock = table.lock(index, head)?;
        if self.bucket(run, event, caller, table, index, None)? != head {
            return Err(Bad);
        }
        let mut cursor = head;
        for traversed in 1..=table.len()? {
            let entry = table.get(cursor)?;
            // The preceding full get observed a miss on this exact
            // key. A different outcome here would imply a stale object.
            if self.matches(run, event, caller, entry, hash)? {
                return Err(Bad);
            }
            let next = self.field(run, event, caller, entry, 3)?;
            if next != NULL {
                cursor = next;
                continue;
            }
            let node = self.construct(run, event, caller, values)?;
            let id = self
                .body
                .delivery
                .activation
                .as_ref()
                .and_then(|a| a.write())
                .ok_or(Bad)?
                .node_fields[3];
            if run.store_member(event, caller, id, cursor)? != node.reference() {
                return Err(Bad);
            }
            lock.append(cursor, node)?;
            let Op::Monitor {
                enter: false,
                register,
            } = run.step(event, caller)?
            else {
                return Err(Bad);
            };
            if caller.frame.get(register)? != head {
                return Err(Bad);
            }
            return Ok((node, traversed as i32));
        }
        Err(Bad)
    }
    pub(super) fn lookup(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        hash: i32,
    ) -> Result<Value> {
        let old = self.prior.and_then(|o| o.written.as_ref()).ok_or(Bad)?;
        if old.receiver != self.record.receiver || old.table.validate()? == 0 {
            return Err(Bad);
        }
        let table = &old.table;
        let index = self.index(run, event, caller, table, hash)?;
        let mut cursor = self.bucket(run, event, caller, table, index, None)?;
        for _ in 0..table.len()? {
            if cursor == NULL {
                break;
            }
            let entry = table.get(cursor)?;
            if self.matches(run, event, caller, entry, hash)? {
                return self.field(run, event, caller, entry, 2);
            }
            cursor = self.field(run, event, caller, entry, 3)?;
        }
        if cursor != NULL {
            return Err(Bad);
        }
        Ok(NULL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_arrays_use_value_equality_with_checked_opaque_references() {
        let mut runtime = early::Runtime::new(&crate::dex::bootstrap::Early::default());
        let locale = runtime.locale_us().unwrap();
        let key = |v: Value| [Some(v), Some(Value::DefaultTimeZone), Some(locale)];
        let first = key(runtime.literal("yyyy : HH:mm 🌙").unwrap());
        let same = key(runtime.literal("yyyy : HH:mm 🌙").unwrap());
        assert_ne!(first, same);
        assert_eq!(same_arrays(&runtime, &first, &same), Ok(true));
        let other = key(runtime.literal("yyyy : HH:mm").unwrap());
        assert_eq!(same_arrays(&runtime, &first, &other), Ok(false));
        // These Java strings collide under String.hashCode.
        let one = key(runtime.literal("Aa").unwrap());
        let two = key(runtime.literal("BB").unwrap());
        assert_eq!(same_arrays(&runtime, &one, &two), Ok(false));
        for malformed in [
            [None; 3],
            key(Value::NewString(254)),
            key(Value::AtomicAccessor),
            key(locale),
            [one[0], Some(Value::MapNode(0)), one[2]],
            [one[0], one[1], Some(Value::FormatKey(0))],
        ] {
            assert!(same_arrays(&runtime, &one, &malformed).is_err());
        }
    }
    #[test]
    fn second_formatter_does_not_recycle_live_parser_handles() {
        let mut runtime = early::Runtime::new(&crate::dex::bootstrap::Early::default());
        assert!(runtime.next_formatter().is_err());
        let first = runtime.literal("initial").unwrap();
        for _ in 1..32 {
            runtime.literal("a").unwrap();
        }
        assert!(runtime.literal("full").is_err());
        runtime.next_formatter().unwrap();
        assert!(runtime.next_formatter().is_err());
        for _ in 0..32 {
            runtime.literal("b").unwrap();
        }
        assert!(runtime.literal("overflow").is_err());
        assert_eq!(runtime.generated_string(first), Ok("initial"));
    }
}
