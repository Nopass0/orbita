//! Follow the concrete putIfAbsent on an unshared, newly constructed map.
//! DEX owns the hash, capacity, bucket displacement, count and threshold.
//! Validate each displacement against the addressed object before a CAS.
use super::*;
use map_init::Payload;
#[path = "opening_map_atomic.rs"]
mod atomic;
#[path = "opening_map_slots.rs"]
mod slots;

const NULL: Value = Value::Int(0);
const TABLE: Value = Value::MapBuckets;
const NODE: Value = Value::MapNode;

struct Access<'a> {
    body: &'a Inherited,
    app: usize,
    state: &'a map_init::State,
    record: &'a Requested,
}

pub(super) struct Written {
    entered: [usize; 8],
    receiver: Value,
    table: Payload,
    index: usize,
    node: [Value; 4],
    pub(super) result: Value,
}

fn order(body: &Inherited) -> Result<[usize; 8]> {
    let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
    let [put, init, read, node, swap, count] = plan.write().ok_or(Bad)?.keys();
    Ok([
        put,
        plan.key_hash().ok_or(Bad)?.key(),
        plan.spread_key().ok_or(Bad)?,
        init,
        read,
        node,
        swap,
        count,
    ])
}

impl Written {
    pub(super) fn completed(&self) -> usize {
        // Nested calls plus putIfAbsent, the cache lookup and its factory.
        self.entered.len() + 3
    }
    pub(super) fn keys(&self) -> [usize; 8] {
        self.entered
    }
    pub(super) fn validate(
        &self,
        body: &Inherited,
        record: &Requested,
        capacity: i32,
        spread: i32,
    ) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let link = plan.map.init.as_ref().ok_or(Bad)?;
        let table = plan.search().ok_or(Bad)?;
        let control = link.layout.targets.first().ok_or(Bad)?;
        let count = link.layout.targets.get(2).ok_or(Bad)?;
        let n = self.table.count()?;
        if self.entered != order(body)?
            || self.receiver != record.receiver
            || !n.is_power_of_two()
            || n != usize::try_from(capacity).map_err(|_| Bad)?
            || self.index != (usize::try_from(spread).map_err(|_| Bad)? & (n - 1))
            || self.node
                != [
                    Value::Int(spread),
                    Value::FormatKey,
                    Value::DateFormat,
                    NULL,
                ]
            || self.result != self.node[2]
            || record.payload.count()? != link.layout.map_fields
        {
            return Err(Bad);
        }
        for index in 0..record.payload.count()? {
            let expected = if index == table.index || index == count.index {
                1
            } else if index == control.index {
                (n - (n >> 2)) as u64
            } else {
                0
            };
            if record.payload.word(index)? != expected {
                return Err(Bad);
            }
        }
        for index in 0..n {
            if self.table.word(index)? != u64::from(index == self.index) {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let map = plan.write().ok_or(Bad)?;
        let [factory, lookup, _] = plan.dispatch.as_ref().ok_or(Bad)?.keys();
        let capacity = self.table.count()?;
        let Value::Int(hash) = self.node[0] else {
            return Err(Bad);
        };
        writeln!(out,"APK prologue map_written returned={}/{} init={} read={} ctor={} swap={} count={} capacity={} threshold={} hash={} index={} size=1 old=null",
            map.file,map.put.id,map.init.id,map.read.id,map.node.id,map.swap.id,map.count.id,capacity,capacity-(capacity>>2),hash,self.index).map_err(|_|Bad)?;
        let method = plan.insertion().ok_or(Bad)?.0;
        writeln!(
            out,
            "APK prologue format_complete put={}/{} lookup={}/{} factory={}/{} result=formatter",
            method >> 16,
            method & 65535,
            lookup >> 16,
            lookup & 65535,
            factory >> 16,
            factory & 65535
        )
        .map_err(|_| Bad)
    }
}

impl Formatting {
    fn returned_value(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        expected: Value,
    ) -> Result<Value> {
        let Op::Return(Some(reg)) = self.step(event, active)? else {
            return Err(Bad);
        };
        let value = active.frame.get(reg)?;
        if value != expected {
            return Err(Bad);
        }
        Ok(value)
    }
    fn checked_cast(
        &mut self,
        event: &mut Event<'_>,
        active: &mut linked::Active<'_>,
        expected: Value,
        kind: u16,
    ) -> Result<()> {
        let Op::Startup(StartupOp::Cast { object, interface }) = self.step(event, active)? else {
            return Err(Bad);
        };
        if active.frame.get(object)? != expected || interface != kind {
            return Err(Bad);
        }
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn write_map(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        chain: &Chain,
        delegate: &mut linked::Active<'_>,
        lookup: &mut linked::Active<'_>,
        factory: &mut linked::Active<'_>,
    ) -> Result<Written> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let search = plan.search().ok_or(Bad)?;
        let link = plan.dispatch.as_ref().ok_or(Bad)?;
        let handler = plan.write().ok_or(Bad)?;
        let (_, target, args) = self.delegate.ok_or(Bad)?;
        let [map, key, value, flag] = args;
        if target != usize::from(handler.put.id)
            || self.request != Some((link.get, map, key))
            || value != Value::DateFormat
            || flag != Value::Int(1)
        {
            return Err(Bad);
        }
        let access = Access {
            body,
            app,
            state: chain.map.as_ref().ok_or(Bad)?,
            record: chain.instance.as_ref().ok_or(Bad)?.request(map)?,
        };
        let start = self.entered.len();
        let put = handler.keys()[0];
        let mut active = event.enter_linked(body, app, put, &args)?;
        self.entered.push(put);
        self.call_exact(event, &mut active, search.hash, [key])?;
        let hashed = self.hash_key(event, body, app, &mut active)?;
        if self.computed.as_ref() != Some(&hashed) {
            return Err(Bad);
        }
        let hash = self.spread(event, body, app, &mut active)?;
        if self.miss.as_ref().ok_or(Bad)?.spread != hash {
            return Err(Bad);
        }

        access.empty_table(self, event, &mut active)?;
        let table = access.initialize(self, event, &mut active)?;
        let Op::ArrayLength(dst, src) = self.step(event, &mut active)? else {
            return Err(Bad);
        };
        if active.frame.get(src)? != TABLE {
            return Err(Bad);
        }
        let n = table.count()?;
        active.frame.put(dst, Value::Int(n as i32));
        let index = usize::try_from(hash).map_err(|_| Bad)? & (n - 1);
        access.bucket(self, event, &mut active, &table, index, false)?;
        let node = access.construct(
            self,
            event,
            &mut active,
            [Value::Int(hash), key, value, NULL],
        )?;
        access.bucket(self, event, &mut active, &table, index, true)?;
        access.increment(self, event, &mut active)?;

        let old = self.returned_value(event, &mut active, NULL)?;
        self.deliver(event, delegate, old)?;
        let old = self.returned_value(event, delegate, NULL)?;
        self.deliver(event, lookup, old)?;
        self.checked_cast(event, lookup, old, link.format)?;
        let selected = self.returned_value(event, lookup, value)?;
        self.deliver(event, factory, selected)?;
        self.checked_cast(event, factory, selected, plan.creation().ok_or(Bad)?.format)?;
        let result = self.returned_value(event, factory, selected)?;
        let entered = self
            .entered
            .get(start..)
            .ok_or(Bad)?
            .try_into()
            .map_err(|_| Bad)?;
        Ok(Written {
            entered,
            receiver: map,
            table,
            index,
            node,
            result,
        })
    }
}
