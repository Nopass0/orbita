//! Reference slots are one-based indexes into an event-private vector.
//! The monitor covers only a validated node at the head of this table.
//! Taking a copy for reads avoids retaining a borrow across guest code.
use super::*;
use core::cell::{Cell, RefCell};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Node {
    pub(super) id: u8,
    pub(super) fields: [Value; 4],
}

impl Node {
    pub(super) fn reference(self) -> Value {
        Value::MapNode(self.id)
    }
    pub(super) fn hash(self) -> Result<i32> {
        let Value::Int(hash @ 0..) = self.fields[0] else {
            return Err(Bad);
        };
        Ok(hash)
    }
    fn check(&self, next: usize) -> Result<()> {
        if usize::from(self.id) != next
            || self.fields[1] != Value::FormatKey(self.id)
            || self.fields[2] != Value::DateFormat(self.id)
            || self.fields[3] != NULL
        {
            return Err(Bad);
        }
        Ok(())
    }
}

pub(super) struct Table {
    slots: Payload,
    nodes: RefCell<Vec<Node>>,
    monitor: Cell<Option<Value>>,
}
impl Table {
    pub(super) fn new(slots: Payload) -> Result<Self> {
        if !slots.count()?.is_power_of_two() || !slots.empty()? {
            return Err(Bad);
        }
        Ok(Self {
            slots,
            nodes: RefCell::new(Vec::new()),
            monitor: Cell::new(None),
        })
    }
    pub(super) fn capacity(&self) -> Result<usize> {
        self.slots.count()
    }
    pub(super) fn len(&self) -> Result<usize> {
        Ok(self.nodes.try_borrow().map_err(|_| Bad)?.len())
    }
    pub(super) fn index(&self, hash: i32) -> Result<usize> {
        Ok(usize::try_from(hash).map_err(|_| Bad)? & (self.capacity()? - 1))
    }
    pub(super) fn get(&self, reference: Value) -> Result<Node> {
        let Value::MapNode(id) = reference else {
            return Err(Bad);
        };
        let entry = *self
            .nodes
            .try_borrow()
            .map_err(|_| Bad)?
            .get(usize::from(id))
            .ok_or(Bad)?;
        if entry.id != id {
            return Err(Bad);
        }
        Ok(entry)
    }
    pub(super) fn head(&self, index: usize, offset: i64) -> Result<Value> {
        let raw = self.slots.load_at(index, offset)?;
        if raw == 0 {
            return Ok(NULL);
        }
        let value = Value::MapNode(u8::try_from(raw - 1).map_err(|_| Bad)?);
        if self.index(self.get(value)?.hash()?)? != index {
            return Err(Bad);
        }
        Ok(value)
    }
    fn slot(&self, index: usize) -> Result<Value> {
        self.head(index, Payload::offset(index, self.capacity()?)?)
    }
    pub(super) fn publish(&self, index: usize, offset: i64, node: Node) -> Result<()> {
        let mut nodes = self.nodes.try_borrow_mut().map_err(|_| Bad)?;
        node.check(nodes.len())?;
        if self.monitor.get().is_some()
            || nodes.len() >= self.capacity()?
            || self.index(node.hash()?)? != index
        {
            return Err(Bad);
        }
        if !self
            .slots
            .compare_at(index, offset, 0, u64::from(node.id) + 1)?
        {
            return Err(Bad);
        }
        nodes.push(node);
        Ok(())
    }
    pub(super) fn lock(&self, index: usize, head: Value) -> Result<Locked<'_>> {
        if self.monitor.get().is_some() || head == NULL || self.slot(index)? != head {
            return Err(Bad);
        }
        self.monitor.set(Some(head));
        Ok(Locked {
            table: self,
            index,
            head,
        })
    }
    pub(super) fn validate(&self) -> Result<usize> {
        let count = self.len()?;
        if count > self.capacity()? || self.monitor.get().is_some() {
            return Err(Bad);
        }
        let mut seen = 0u64;
        for index in 0..self.capacity()? {
            let mut cursor = self.slot(index)?;
            while cursor != NULL {
                let node = self.get(cursor)?;
                let bit = 1u64.checked_shl(u32::from(node.id)).ok_or(Bad)?;
                if seen & bit != 0 || self.index(node.hash()?)? != index {
                    return Err(Bad);
                }
                seen |= bit;
                cursor = node.fields[3];
            }
        }
        if seen.count_ones() as usize != count {
            return Err(Bad);
        }
        Ok(count)
    }
}
pub(super) struct Locked<'a> {
    table: &'a Table,
    index: usize,
    head: Value,
}
impl Locked<'_> {
    pub(super) fn append(&self, tail: Value, node: Node) -> Result<()> {
        if self.table.monitor.get() != Some(self.head)
            || self.table.slot(self.index)? != self.head
            || self.table.index(node.hash()?)? != self.index
        {
            return Err(Bad);
        }
        let last = self.table.get(tail)?;
        if last.fields[3] != NULL || self.table.index(last.hash()?)? != self.index {
            return Err(Bad);
        }
        let mut nodes = self.table.nodes.try_borrow_mut().map_err(|_| Bad)?;
        if nodes.len() >= self.table.capacity()? {
            return Err(Bad);
        }
        node.check(nodes.len())?;
        nodes.get_mut(usize::from(last.id)).ok_or(Bad)?.fields[3] = node.reference();
        nodes.push(node);
        Ok(())
    }
}
impl Drop for Locked<'_> {
    fn drop(&mut self) {
        self.table.monitor.set(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn node(id: u8, hash: i32) -> Node {
        Node {
            id,
            fields: [
                Value::Int(hash),
                Value::FormatKey(id),
                Value::DateFormat(id),
                NULL,
            ],
        }
    }
    #[test]
    fn stale_offsets_duplicate_nodes_and_unrelated_fields_never_publish() {
        let t = Table::new(Payload::new(8).unwrap()).unwrap();
        assert!(Table::new(Payload::new(7).unwrap()).is_err());
        assert!(t.index(-1).is_err());
        for (slot, offset, n) in [
            (0, 8, node(1, 0)),
            (0, 16, node(0, 0)),
            (1, 16, node(0, 8)),
            (1, 8, node(0, -1)),
        ] {
            assert!(t.publish(slot, offset, n).is_err());
        }
        for capability in [
            Value::AtomicAccessor,
            Value::MapNode(0),
            Value::FormatKey(0),
            Value::DateFormat(1),
        ] {
            let mut fake = node(0, 0);
            fake.fields[2] = capability;
            assert!(t.publish(0, 8, fake).is_err());
        }
        assert_eq!(t.validate(), Ok(0));
        t.publish(0, 8, node(0, 8)).unwrap();
        assert!(t.publish(0, 8, node(1, 16)).is_err());
        assert!(t.get(Value::FormatKey(0)).is_err());
        assert_eq!(t.head(0, 8), Ok(Value::MapNode(0)));
        assert!(t.head(0, 16).is_err());
        assert_eq!(t.validate(), Ok(1));
    }
    #[test]
    fn buckets_support_collisions_without_replacing_entries_or_retaining_locks() {
        let t = Table::new(Payload::new(16).unwrap()).unwrap();
        t.publish(2, 24, node(0, 2)).unwrap();
        t.publish(3, 32, node(1, 3)).unwrap();
        assert!(t.lock(3, Value::MapNode(0)).is_err());
        let head = Value::MapNode(0);
        let other = Value::MapNode(1);
        {
            let lock = t.lock(2, head).unwrap();
            assert!(t.lock(2, head).is_err());
            assert!(t.validate().is_err());
            assert!(lock.append(other, node(2, 18)).is_err());
            assert!(lock.append(head, node(2, 19)).is_err());
            lock.append(head, node(2, 18)).unwrap();
            assert!(lock.append(head, node(3, 34)).is_err());
            lock.append(Value::MapNode(2), node(3, 34)).unwrap();
        }
        assert_eq!(t.slot(2), Ok(head));
        assert_eq!(t.get(head).unwrap().fields[3], Value::MapNode(2));
        assert_eq!(t.get(other).unwrap().fields[3], NULL);
        assert_eq!(t.validate(), Ok(4));
        assert!(t.lock(2, head).is_ok());
    }
}
