//! Execute the DEX table helpers. The map is private until the whole
//! call has returned. A competing writer, a stale word or an unsupported
//! path aborts this opening and cannot expose a half-built cache.
use super::*;

impl Access<'_> {
    pub(super) fn initialize(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
    ) -> Result<Payload> {
        let plan = self.body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.map.init.as_ref().ok_or(Bad)?;
        let get = plan.search().ok_or(Bad)?;
        let binding = plan.write().ok_or(Bad)?;
        let control = link.layout.targets.first().ok_or(Bad)?;
        let receiver = self.record.receiver;
        let key = binding.keys()[1];
        run.call_exact(event, caller, usize::from(binding.init.id), [receiver])?;
        let mut active = event.enter_linked(self.body, self.app, key, &[receiver])?;
        run.entered.push(key);
        self.empty_table(run, event, &mut active)?;
        let capacity = self.size_control(run, event, &mut active)?;
        if capacity != self.record.build.as_ref().ok_or(Bad)?.control()?
            || !(capacity as u32).is_power_of_two()
            || capacity <= 0
        {
            return Err(Bad);
        }
        self.static_read(run, event, &mut active, link.local_access)?;
        self.static_read(run, event, &mut active, control.destination)?;
        let (reg, offset) = self.range(run, event, &mut active, binding.cas_int, receiver)?;
        if active.frame.get(reg)? != Value::Int(capacity)
            || active.frame.get(reg + 1)? != Value::Int(-1)
        {
            return Err(Bad);
        }
        let locked = u64::from(u32::MAX);
        if !self
            .record
            .payload
            .compare_at(control.index, offset, capacity as u64, locked)?
        {
            return Err(Bad);
        }
        run.deliver(event, &mut active, Value::Int(1))?;
        self.empty_table(run, event, &mut active)?;

        let Op::NewArray(dst, len) = run.step(event, &mut active)? else {
            return Err(Bad);
        };
        let Value::Int(size) = active.frame.get(len)? else {
            return Err(Bad);
        };
        if size != capacity {
            return Err(Bad);
        }
        let table = Payload::new(usize::try_from(size).map_err(|_| Bad)?)?;
        active.frame.put(dst, TABLE);
        if run.store_member(event, &mut active, get.table, receiver)? != TABLE {
            return Err(Bad);
        }
        self.record.payload.replace_word(get.index, 0, 1)?;
        let Value::Int(limit) = run.store_member(event, &mut active, control.id, receiver)? else {
            return Err(Bad);
        };
        if limit != size - (size >> 2) {
            return Err(Bad);
        }
        self.record
            .payload
            .replace_word(control.index, locked, limit as u64)?;
        let result = run.returned_value(event, &mut active, TABLE)?;
        run.deliver(event, caller, result)?;
        Ok(table)
    }

    pub(super) fn bucket(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        table: &Table,
        index: usize,
        insert: Option<Node>,
    ) -> Result<Value> {
        let plan = self.body.delivery.activation.as_ref().ok_or(Bad)?;
        let binding = plan.write().ok_or(Bad)?;
        let get = plan.search().ok_or(Bad)?;
        let link = plan.map.init.as_ref().ok_or(Bad)?;
        let swap = insert.is_some();
        let args = [
            TABLE,
            Value::Int(index as i32),
            NULL,
            insert.map_or(NULL, Node::reference),
        ];
        let key = if swap {
            run.call_exact(event, caller, usize::from(binding.swap.id), args)?;
            binding.keys()[4]
        } else {
            run.call_exact(
                event,
                caller,
                usize::from(binding.read.id),
                [args[0], args[1]],
            )?;
            binding.keys()[2]
        };
        let mut active =
            event.enter_linked(self.body, self.app, key, &args[..if swap { 4 } else { 2 }])?;
        run.entered.push(key);
        self.static_read(run, event, &mut active, link.local_access)?;
        self.static_read(run, event, &mut active, link.layout.shift_field)?;
        self.static_read(run, event, &mut active, link.layout.base_field)?;
        let expected = if let Some(node) = insert {
            let (reg, offset) = self.range(run, event, &mut active, binding.cas_object, TABLE)?;
            if active.frame.get(reg)? != NULL || active.frame.get(reg + 1)? != node.reference() {
                return Err(Bad);
            }
            table.publish(index, offset, node)?;
            run.deliver(event, &mut active, Value::Int(1))?;
            Value::Int(1)
        } else {
            let offset = Payload::offset(index, table.capacity()?)?;
            let [low, high] = crate::activity::wide::words(offset);
            let args = run.call_wide(
                event,
                &mut active,
                binding.volatile,
                [Value::AtomicAccessor, TABLE, low, high],
                4,
            )?;
            let reference = table.head(index, crate::activity::wide::value(&args[2..])?)?;
            run.deliver(event, &mut active, reference)?;
            run.checked_cast(event, &mut active, reference, get.node)?;
            reference
        };
        let result = run.returned_value(event, &mut active, expected)?;
        run.deliver(event, caller, result)?;
        Ok(result)
    }

    pub(super) fn construct(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        values: [Value; 4],
    ) -> Result<Node> {
        let plan = self.body.delivery.activation.as_ref().ok_or(Bad)?;
        let binding = plan.write().ok_or(Bad)?;
        let Op::Startup(StartupOp::Allocate { dst, kind }) = run.step(event, caller)? else {
            return Err(Bad);
        };
        if kind != plan.search().ok_or(Bad)?.node {
            return Err(Bad);
        }
        let identity = Value::MapNode(run.slot);
        caller.frame.put(dst, identity);
        let [hash, key, value, next] = values;
        let args = [identity, hash, key, value, next];
        run.call_exact(event, caller, usize::from(binding.node.id), args)?;
        let ctor = binding.keys()[3];
        let mut active = event.enter_linked(self.body, self.app, ctor, &args)?;
        run.entered.push(ctor);
        run.call_exact(event, &mut active, binding.object, [identity])?;
        let mut node = [NULL; 4];
        for (slot, id) in node.iter_mut().zip(binding.node_fields) {
            *slot = run.store_member(event, &mut active, id, identity)?;
        }
        if node != values || !matches!(run.step(event, &mut active)?, Op::Return(None)) {
            return Err(Bad);
        }
        Ok(Node {
            id: run.slot,
            fields: node,
        })
    }

    pub(super) fn increment(
        &self,
        run: &mut Formatting,
        event: &mut Event<'_>,
        caller: &mut linked::Active<'_>,
        table: &Table,
        traversed: i32,
    ) -> Result<()> {
        let plan = self.body.delivery.activation.as_ref().ok_or(Bad)?;
        let binding = plan.write().ok_or(Bad)?;
        let link = plan.map.init.as_ref().ok_or(Bad)?;
        let base = link.layout.targets.get(2).ok_or(Bad)?;
        let key = binding.keys()[5];
        let receiver = self.record.receiver;
        let [low, high] = crate::activity::wide::words(1);
        let args = run.call_wide(
            event,
            caller,
            usize::from(binding.count.id),
            [receiver, low, high, Value::Int(traversed)],
            2,
        )?;
        let mut active = event.enter_linked(self.body, self.app, key, &args)?;
        run.entered.push(key);
        let (dst, cells) = self.member(
            run,
            event,
            &mut active,
            binding.counters.0,
            binding.counters.1,
        )?;
        if cells != 0 {
            return Err(Bad);
        }
        active.frame.put(dst, NULL);
        self.static_read(run, event, &mut active, link.local_access)?;
        self.static_read(run, event, &mut active, base.destination)?;
        let (dst, count) = self.member(run, event, &mut active, base.id, base.index)?;
        if count.checked_add(1) != Some(table.len()? as u64) {
            return Err(Bad);
        }
        active.frame.put_long(dst, count as i64)?;
        let (reg, offset) = self.range(run, event, &mut active, binding.cas_long, receiver)?;
        let old = active.frame.long(reg)?;
        let new = active.frame.long(reg + 2)?;
        if old != count as i64
            || new != old + 1
            || !self
                .record
                .payload
                .compare_at(base.index, offset, old as u64, new as u64)?
        {
            return Err(Bad);
        }
        run.deliver(event, &mut active, Value::Int(1))?;
        self.size_control(run, event, &mut active)?;
        if !matches!(run.step(event, &mut active)?, Op::Return(None)) {
            return Err(Bad);
        }
        Ok(())
    }
}
