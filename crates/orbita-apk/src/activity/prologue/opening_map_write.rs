//! Follow concrete putIfAbsent calls on the same event-private map.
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
use alloc::rc::Rc;
#[path = "opening_map_nodes.rs"]
mod nodes;
use nodes::{Node, Table};
#[path = "opening_map_read.rs"]
mod read;

struct Access<'a> {
    body: &'a Inherited,
    app: usize,
    state: &'a map_init::State,
    record: &'a Requested,
    prior: Option<&'a Formatting>,
}

pub(super) struct Written {
    entered: Vec<usize>,
    receiver: Value,
    table: Rc<Table>,
    index: usize,
    node: Node,
    traversed: i32,
    compared: bool,
    pub(super) result: Value,
}

impl Written {
    pub(super) fn completed(&self) -> usize {
        // Nested calls plus putIfAbsent, the cache lookup and its factory.
        self.entered.len() + 3
    }
    pub(super) fn keys(&self) -> impl Iterator<Item = usize> + '_ {
        self.entered.iter().copied()
    }
    pub(super) fn same_table(&self, other: &Self) -> bool {
        self.receiver == other.receiver && Rc::ptr_eq(&self.table, &other.table)
    }
    pub(super) fn total_nodes(&self) -> Result<usize> {
        self.table.len()
    }
    pub(super) fn summary(&self, out: &mut dyn core::fmt::Write) -> Result<()> {
        writeln!(
            out,
            "APK prologue map_reused hash={} index={} size={} traversed={} threshold={} old=null",
            self.node.hash()?,
            self.index,
            self.table.len()?,
            self.traversed,
            self.table.capacity()? * 3 / 4
        )
        .map_err(|_| Bad)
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
        let n = self.table.capacity()?;
        let entries = self.table.validate()?;
        let [put, init, read, node, swap, add] = plan.write().ok_or(Bad)?.keys();
        let slot = self.node.id;
        let expected = [
            put,
            plan.key_hash().ok_or(Bad)?.key(),
            plan.spread_key().ok_or(Bad)?,
        ]
        .into_iter()
        .chain((slot == 0).then_some(init))
        .chain([read])
        .chain((self.traversed > 0).then_some(read))
        .chain(plan.equality().filter(|_| self.compared))
        .chain([node])
        .chain((self.traversed == 0).then_some(swap))
        .chain([add]);
        let stored = self.table.get(self.node.reference())?;
        if !self.keys().eq(expected)
            || self.receiver != record.receiver
            || n != usize::try_from(capacity).map_err(|_| Bad)?
            || entries == 0
            || entries > 2
            || self.index != self.table.index(spread)?
            || !(0..=i32::from(slot)).contains(&self.traversed)
            || self.node.fields
                != [
                    Value::Int(spread),
                    Value::FormatKey(slot),
                    Value::DateFormat(slot),
                    NULL,
                ]
            || self.result != self.node.fields[2]
            || stored.fields[..3] != self.node.fields[..3]
            || record.payload.count()? != link.layout.map_fields
        {
            return Err(Bad);
        }
        for index in 0..record.payload.count()? {
            let expected = if index == table.index {
                1
            } else if index == count.index {
                entries as u64
            } else if index == control.index {
                (n - (n >> 2)) as u64
            } else {
                0
            };
            if record.payload.word(index)? != expected {
                return Err(Bad);
            }
        }
        Ok(())
    }
    pub(super) fn report(&self, body: &Inherited, out: &mut dyn core::fmt::Write) -> Result<()> {
        let plan = body.delivery.activation.as_ref().ok_or(Bad)?;
        let map = plan.write().ok_or(Bad)?;
        let [factory, lookup, _] = plan.dispatch.as_ref().ok_or(Bad)?.keys();
        let capacity = self.table.capacity()?;
        let Value::Int(hash) = self.node.fields[0] else {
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
    pub(super) fn read_map(
        &mut self,
        event: &mut Event<'_>,
        body: &Inherited,
        app: usize,
        chain: &Chain,
        get: &mut linked::Active<'_>,
        hash: i32,
    ) -> Result<Value> {
        let map = self.request.ok_or(Bad)?.1;
        Access {
            body,
            app,
            state: chain.map.as_ref().ok_or(Bad)?,
            record: chain.instance.as_ref().ok_or(Bad)?.request(map)?,
            prior: chain.call.as_ref(),
        }
        .lookup(self, event, get, hash)
    }

    pub(super) fn returned_value(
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
    pub(super) fn checked_cast(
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
            || value != Value::DateFormat(self.slot)
            || flag != Value::Int(1)
        {
            return Err(Bad);
        }
        let access = Access {
            body,
            app,
            state: chain.map.as_ref().ok_or(Bad)?,
            record: chain.instance.as_ref().ok_or(Bad)?.request(map)?,
            prior: chain.call.as_ref(),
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
        if self.lookup.as_ref().ok_or(Bad)?.spread != hash {
            return Err(Bad);
        }

        let table = if let Some(first) = &chain.call {
            let original = first.written.as_ref().ok_or(Bad)?;
            let (dst, reference) =
                access.member(self, event, &mut active, search.table, search.index)?;
            if original.receiver != map || reference != 1 {
                return Err(Bad);
            }
            active.frame.put(dst, TABLE);
            Rc::clone(&original.table)
        } else {
            access.empty_table(self, event, &mut active)?;
            Rc::new(Table::new(access.initialize(self, event, &mut active)?)?)
        };
        let index = access.index(self, event, &mut active, &table, hash)?;
        let current = access.bucket(self, event, &mut active, &table, index, None)?;
        let compared = current != NULL && table.get(current)?.hash()? == hash;
        let values = [Value::Int(hash), key, value, NULL];
        let (node, traversed) = if current == NULL {
            let node = access.construct(self, event, &mut active, values)?;
            access.bucket(self, event, &mut active, &table, index, Some(node))?;
            (node, 0)
        } else {
            access.collide(self, event, &mut active, &table, current, values)?
        };
        access.increment(self, event, &mut active, &table, traversed)?;

        let old = self.returned_value(event, &mut active, NULL)?;
        self.deliver(event, delegate, old)?;
        let old = self.returned_value(event, delegate, NULL)?;
        self.deliver(event, lookup, old)?;
        self.checked_cast(event, lookup, old, link.format)?;
        let selected = self.returned_value(event, lookup, value)?;
        self.deliver(event, factory, selected)?;
        self.checked_cast(event, factory, selected, plan.creation().ok_or(Bad)?.format)?;
        let result = self.returned_value(event, factory, selected)?;
        let entered = self.entered.get(start..).ok_or(Bad)?.to_vec();
        Ok(Written {
            entered,
            receiver: map,
            table,
            index,
            node,
            traversed,
            compared,
            result,
        })
    }
}
