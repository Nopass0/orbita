//! An event owns every allocation. Field values and weak references are
//! non-owning handles. Dropping the event also releases cyclic object graphs.
use super::*;
use core::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
#[path = "provider_discovery_fixed.rs"]
mod fixed;
#[path = "provider_discovery_lock_state.rs"]
mod lock_state;
const FIRST: usize = usize::MAX - 256;

#[derive(Default)]
enum Body {
    #[default]
    Fresh,
    Instance,
    Constant {
        label: u16,
        ordinal: usize,
    },
    Reference(AtomicUsize),
    Integer(AtomicI32),
    ReadWrite(lock_state::State),
    View {
        object: Value,
        write: bool,
    },
    ThreadLocal(BTreeMap<core::num::NonZeroU64, Value>),
    TextPaint {
        pixels: Option<u32>,
    },
    Pool(fixed::Pool),
    Weak(Value),
    List(Vec<Value>),
    Map(Vec<(Value, Value)>),
    WeakMap(Vec<(Value, Value)>),
    Array {
        length: usize,
        items: Vec<Value>,
    },
}

struct Object {
    ty: u16,
    body: Body,
    fields: Vec<(u16, Value)>,
}

#[derive(Default)]
pub(super) struct Heap {
    items: Vec<Object>,
    partition: usize,
    stem: Option<(u16, u16, Value, String)>,
    statics: Vec<(u16, u16, Value)>,
    active: Vec<(u16, Option<Value>)>,
    initialized: Vec<u16>,
    indexed: Option<(usize, Value, Value)>,
    parent: Option<(usize, Value)>,
}

impl Heap {
    fn index(&self, value: Value) -> Result<usize> {
        let Value::Object(id) = value else {
            return Err(Bad);
        };
        (FIRST - self.partition).checked_sub(id).ok_or(Bad)
    }

    fn get(&self, value: Value) -> Result<&Object> {
        self.items.get(self.index(value)?).ok_or(Bad)
    }

    fn get_mut(&mut self, value: Value) -> Result<&mut Object> {
        let index = self.index(value)?;
        self.items.get_mut(index).ok_or(Bad)
    }

    // This path is linked only for an exact listener class whose
    // ancestry uses Object identity for equality and hashing.
    pub(super) fn lookup_key(&self, map: Value, key: Value) -> Result<Option<Value>> {
        if !matches!(self.get(key)?.body, Body::Instance) {
            return Err(Bad);
        }
        let Body::Map(pairs) = &self.get(map)?.body else {
            return Err(Bad);
        };
        Ok(pairs
            .iter()
            .find(|&&(k, _)| k == key)
            .map(|&(_, value)| value))
    }
    pub(super) fn insert_identity(&mut self, map: Value, key: Value, entry: Value) -> Result<()> {
        if self.indexed.is_some()
            || !self.active.is_empty()
            || self.lookup_key(map, key)?.is_some()
            || !matches!(self.get(entry)?.body, Body::Instance)
        {
            return Err(Bad);
        }
        let index = self.index(map)?;
        let Body::Map(pairs) = &mut self.get_mut(map)?.body else {
            return Err(Bad);
        };
        if !pairs.is_empty() {
            return Err(Bad);
        }
        pairs.push((key, entry));
        self.indexed = Some((index, key, entry));
        Ok(())
    }
    pub(super) fn fresh_link(&mut self, map: Value, field: u16, entry: Value) -> Result<()> {
        self.default_zero(map, field)?;
        if !self.active.is_empty()
            || map == entry
            || !matches!(self.get(entry)?.body, Body::Instance)
        {
            return Err(Bad);
        }
        self.get_mut(map)?.fields.push((field, entry));
        Ok(())
    }
    pub(super) fn push_parent(&mut self, list: Value, value: Value, ty: u16) -> Result<()> {
        let state = self.get(value)?;
        if !self.active.is_empty()
            || state.ty != ty
            || !matches!(state.body, Body::Constant { .. })
            || self.parent.is_some()
            || !self.list_is_empty(list)?
        {
            return Err(Bad);
        }
        let index = self.index(list)?;
        let Body::List(items) = &mut self.get_mut(list)?.body else {
            return Err(Bad);
        };
        items.push(value);
        self.parent = Some((index, value));
        Ok(())
    }
    pub(super) fn parent_count(&self, list: Value) -> Result<Value> {
        self.only_parent(list)?;
        let Body::List(items) = &self.get(list)?.body else {
            return Err(Bad);
        };
        Ok(Value::Int(i32::try_from(items.len()).map_err(|_| Bad)?))
    }
    pub(super) fn pop_parent(&mut self, list: Value, index: Value, state: Value) -> Result<Value> {
        if !self.active.is_empty() || self.only_parent(list)? != state {
            return Err(Bad);
        }
        let Value::Int(index) = index else {
            return Err(Bad);
        };
        let Body::List(items) = &mut self.get_mut(list)?.body else {
            return Err(Bad);
        };
        if usize::try_from(index).ok() != items.len().checked_sub(1) {
            return Err(Bad);
        }
        let removed = items.pop().ok_or(Bad)?;
        self.parent = None;
        Ok(removed)
    }
    pub(super) fn only_parent(&self, list: Value) -> Result<Value> {
        let Body::List(items) = &self.get(list)?.body else {
            return Err(Bad);
        };
        let &[value] = items.as_slice() else {
            return Err(Bad);
        };
        if self.parent != Some((self.index(list)?, value)) {
            return Err(Bad);
        }
        Ok(value)
    }
    pub(super) fn list_is_empty(&self, object: Value) -> Result<bool> {
        let Body::List(items) = &self.get(object)?.body else {
            return Err(Bad);
        };
        Ok(items.is_empty())
    }
    pub(super) fn weak(&self, object: Value) -> Result<Value> {
        let Body::Weak(value) = self.get(object)?.body else {
            return Err(Bad);
        };
        if !matches!(self.get(value)?.body, Body::Instance) {
            return Err(Bad);
        }
        Ok(value)
    }

    pub(super) fn value(&self, receiver: Value, field: u16) -> Result<Value> {
        let object = self.get(receiver)?;
        if !matches!(object.body, Body::Instance) {
            return Err(Bad);
        }
        let &(_, value) = object
            .fields
            .iter()
            .find(|&&(f, _)| f == field)
            .ok_or(Bad)?;
        Ok(value)
    }
    // A bound constructor verified these primitive and reference fields
    // absent from all preceding writes. Dalvik zero/null share storage.
    pub(super) fn default_zero(&self, object: Value, field: u16) -> Result<Value> {
        let actor = self.get(object)?;
        if !matches!(actor.body, Body::Instance) || actor.fields.iter().any(|&(f, _)| f == field) {
            return Err(Bad);
        }
        Ok(Value::Int(0))
    }
    pub(super) fn unlocked(&self, object: Value) -> Result<()> {
        match &self.get(object)?.body {
            Body::ReadWrite(state) if state.unlocked() => Ok(()),
            _ => Err(Bad),
        }
    }
    pub(super) fn suspend(&mut self, id: u16, object: Value) -> Result<()> {
        if self.current(id)? != Some(object) || !matches!(self.get(object)?.body, Body::Instance) {
            return Err(Bad);
        }
        self.active.pop();
        Ok(())
    }
    pub(super) fn replace(
        &mut self,
        receiver: Value,
        field: u16,
        expected: Value,
        next: Value,
    ) -> Result<()> {
        if self.value(receiver, field)? != expected {
            return Err(Bad);
        }
        let object = self.get_mut(receiver)?;
        let slot = object
            .fields
            .iter_mut()
            .find(|(f, _)| *f == field)
            .ok_or(Bad)?;
        slot.1 = next;
        Ok(())
    }

    pub(super) fn boolean(&self, receiver: Value, field: u16) -> Result<bool> {
        match self.value(receiver, field)? {
            Value::Int(0) => Ok(false),
            Value::Int(1) => Ok(true),
            _ => Err(Bad),
        }
    }
    pub(super) fn for_configuration() -> Self {
        // The primary, lifecycle and executor graphs occupy three
        // disjoint 64-handle windows in this event.
        Self {
            partition: 192,
            ..Self::default()
        }
    }
    pub(super) fn empty_local(&self, id: u16, field: u16) -> Result<()> {
        match &self.get(self.read(id, field)?)?.body {
            Body::ThreadLocal(entries) if entries.is_empty() => Ok(()),
            _ => Err(Bad),
        }
    }
    pub(super) fn paint_size(&self, paint: Value) -> Result<u32> {
        match self.get(paint)?.body {
            Body::TextPaint { pixels: Some(bits) } => Ok(bits),
            _ => Err(Bad),
        }
    }
    pub(super) fn set_paint_size(&mut self, paint: Value, word: Value) -> Result<()> {
        let Value::Int(word) = word else {
            return Err(Bad);
        };
        if !(1..0x7f80_0000).contains(&word) {
            return Err(Bad);
        }
        let Body::TextPaint { pixels } = &mut self.get_mut(paint)?.body else {
            return Err(Bad);
        };
        *pixels = Some(word as u32);
        Ok(())
    }
    pub(super) fn bind_application(
        &mut self,
        id: u16,
        actor: Value,
        field: u16,
        context: Value,
    ) -> Result<()> {
        if self.current(id)? != Some(actor) || context != Value::Application {
            return Err(Bad);
        }
        let item = self.get_mut(actor)?;
        if !matches!(item.body, Body::Instance) || item.fields.iter().any(|(f, _)| *f == field) {
            return Err(Bad);
        }
        item.fields.push((field, context));
        Ok(())
    }
    pub(super) fn begin_executors(&mut self, id: u16) -> Result<()> {
        if !self.items.is_empty() {
            return Err(Bad);
        }
        self.partition = 128;
        self.begin(id, &[])
    }
    pub(super) fn wrappers(&self, id: u16, fields: [u16; 2]) -> Result<()> {
        let a = self.read(id, fields[0])?;
        let b = self.read(id, fields[1])?;
        if !self.active.is_empty()
            || a == b
            || !matches!(self.get(a)?.body, Body::Instance)
            || !matches!(self.get(b)?.body, Body::Instance)
        {
            return Err(Bad);
        }
        Ok(())
    }

    pub(super) fn begin_primary(&mut self, id: u16) -> Result<()> {
        if !self.items.is_empty() {
            return Err(Bad);
        }
        self.partition = 64;
        self.begin(id, &[])
    }
    pub(super) fn constant(&self, id: u16, field: u16, ty: u16) -> Result<(Value, u16, usize)> {
        let value = self.read(id, field)?;
        let object = self.get(value)?;
        if object.ty != ty {
            return Err(Bad);
        }
        let Body::Constant { label, ordinal } = object.body else {
            return Err(Bad);
        };
        Ok((value, label, ordinal))
    }
    pub(super) fn set_handler(&mut self, receiver: Value, field: u16, value: Value) -> Result<()> {
        let object = self.get_mut(receiver)?;
        if !matches!(object.body, Body::Instance)
            || !matches!(value, Value::Handler(_))
            || object.fields.iter().any(|&(f, _)| f == field)
        {
            return Err(Bad);
        }
        object.fields.push((field, value));
        Ok(())
    }
    pub(super) fn member(&self, receiver: Value, field: u16, ty: u16) -> Result<Value> {
        let object = self.get(receiver)?;
        let &(_, value) = object
            .fields
            .iter()
            .find(|&&(f, _)| f == field)
            .ok_or(Bad)?;
        let next = self.get(value)?;
        if !matches!(object.body, Body::Instance)
            || !matches!(next.body, Body::Instance)
            || next.ty != ty
        {
            return Err(Bad);
        }
        Ok(value)
    }

    pub(super) fn begin(&mut self, id: u16, constants: &[(u16, i64)]) -> Result<()> {
        if !self.active.is_empty() || !self.initialized.is_empty() || !self.statics.is_empty() {
            return Err(Bad);
        }
        self.statics
            .extend(constants.iter().map(|&(f, n)| (id, f, Value::Long(n))));
        self.enter(id, None)
    }

    pub(super) fn begin_caches(&mut self, id: u16, constants: [(u16, i32); 2]) -> Result<()> {
        if constants[0].0 == constants[1].0
            || self
                .statics
                .iter()
                .any(|(_, f, _)| constants.iter().any(|(k, _)| k == f))
        {
            return Err(Bad);
        }
        self.enter(id, None)?;
        self.statics
            .extend(constants.map(|(f, v)| (id, f, Value::Int(v))));
        Ok(())
    }
    pub(super) fn enter(&mut self, id: u16, receiver: Option<Value>) -> Result<()> {
        if self.active.len() >= 10
            || self.active.iter().any(|(m, _)| *m == id)
            || self.initialized.contains(&id)
        {
            return Err(Bad);
        }
        if let Some(object) = receiver
            && !matches!(self.get(object)?.body, Body::Fresh)
        {
            return Err(Bad);
        }
        self.active.push((id, receiver));
        Ok(())
    }

    pub(super) fn current(&self, id: u16) -> Result<Option<Value>> {
        self.active
            .last()
            .filter(|(m, _)| *m == id)
            .map(|(_, v)| *v)
            .ok_or(Bad)
    }

    pub(super) fn ready(&self, id: u16) -> bool {
        self.initialized.contains(&id)
    }

    pub(super) fn finish(&mut self, id: u16) -> Result<()> {
        if let Some(object) = self.current(id)? {
            if !matches!(
                self.get(object)?.body,
                Body::Instance | Body::Constant { .. }
            ) {
                return Err(Bad);
            }
        } else {
            self.initialized.push(id);
        }
        self.active.pop();
        Ok(())
    }

    pub(super) fn allocate(&mut self, ty: u16) -> Result<Value> {
        if self.items.len() >= 64 {
            return Err(Error::Limit);
        }
        let handle = Value::Object(FIRST - self.partition - self.items.len());
        self.items.push(Object {
            ty,
            body: Body::Fresh,
            fields: Vec::new(),
        });
        Ok(handle)
    }

    pub(super) fn platform(&mut self, ty: u16, name: &str, args: &[Value]) -> Result<()> {
        let (&object, params) = args.split_first().ok_or(Bad)?;
        let own = self.active.last().is_some_and(|(_, v)| *v == Some(object));
        let item = self.get(object)?;
        if !matches!(item.body, Body::Fresh) || !own && item.ty != ty {
            return Err(Bad);
        }
        let body = match (name, own, params) {
            ("Ljava/lang/Object;", _, []) => Body::Instance,
            ("Ljava/util/concurrent/locks/ReentrantReadWriteLock;", false, []) => {
                Body::ReadWrite(Default::default())
            }
            ("Ljava/lang/ThreadLocal;", false, []) => Body::ThreadLocal(BTreeMap::new()),
            ("Landroid/text/TextPaint;", false, []) => Body::TextPaint { pixels: None },
            ("Ljava/util/concurrent/atomic/AtomicInteger;", false, [Value::Int(n)]) => {
                Body::Integer(AtomicI32::new(*n))
            }
            ("Ljava/lang/Enum;", true, [Value::String(label), Value::Int(n)]) => Body::Constant {
                label: *label,
                ordinal: usize::try_from(*n).map_err(|_| Bad)?,
            },
            ("Ljava/util/concurrent/atomic/AtomicReference;", false, []) => {
                Body::Reference(AtomicUsize::new(0))
            }
            ("Ljava/lang/ref/WeakReference;", false, [target]) => {
                if matches!(self.get(*target)?.body, Body::Fresh) {
                    return Err(Bad);
                }
                Body::Weak(*target)
            }
            ("Ljava/util/HashMap;", false, []) => Body::Map(Vec::new()),
            ("Ljava/util/WeakHashMap;", false, []) => Body::WeakMap(Vec::new()),
            ("Ljava/util/ArrayList;", false, []) => Body::List(Vec::new()),
            _ => return Err(Error::Framework),
        };
        self.get_mut(object)?.body = body;
        Ok(())
    }

    // The initializer was allocated by reflection, outside the object
    // graph. Admit only that exact receiver on the first synthetic store.
    pub(super) fn capture_initializer(
        &mut self,
        object: Value,
        field: u16,
        receiver: &delegates::Receiver,
        current: usize,
    ) -> Result<()> {
        if self.active.last().and_then(|(_, v)| *v) != Some(object) {
            return Err(Bad);
        }
        let target = self.get_mut(object)?;
        if !matches!(target.body, Body::Fresh) || !target.fields.is_empty() {
            return Err(Bad);
        }
        target.fields.push((field, receiver.captured(current)?));
        Ok(())
    }
    pub(super) fn put(&mut self, object: Value, field: u16, value: Value) -> Result<()> {
        if self.active.last().and_then(|(_, v)| *v) != Some(object) {
            return Err(Bad);
        }
        match value {
            Value::Int(_) => {}
            Value::Object(_) if !matches!(self.get(value)?.body, Body::Fresh) => {}
            _ => return Err(Bad),
        }
        let fields = &mut self.get_mut(object)?.fields;
        if fields.iter().any(|(f, _)| *f == field) {
            return Err(Bad);
        }
        fields.push((field, value));
        Ok(())
    }

    pub(super) fn empty_array(&mut self, ty: u16, length: Value) -> Result<Value> {
        if length != Value::Int(0) {
            return Err(Bad);
        }
        let object = self.allocate(ty)?;
        self.get_mut(object)?.body = Body::Array {
            length: 0,
            items: Vec::new(),
        };
        Ok(object)
    }
    pub(super) fn backing(&self, object: Value, ty: u16) -> Result<()> {
        let value = self.get(object)?;
        match &value.body {
            Body::Array { length: 0, items } if items.is_empty() && value.ty == ty => Ok(()),
            _ => Err(Bad),
        }
    }
    pub(super) fn empty_set(
        &self,
        set: Value,
        id: u16,
        arrays: [u16; 2],
        members: [u16; 2],
        types: [u16; 2],
        size: u16,
    ) -> Result<i32> {
        if types[0] == types[1] {
            return Err(Bad);
        }
        for n in 0..2 {
            let value = self.value(set, members[n])?;
            self.backing(value, types[n])?;
            if value != self.read(id, arrays[n])? {
                return Err(Bad);
            }
        }
        match self.value(set, size)? {
            Value::Int(count @ 0) => Ok(count),
            _ => Err(Bad),
        }
    }
    pub(super) fn array(&mut self, length: Value) -> Result<Value> {
        let Value::Int(n @ 1..=7) = length else {
            return Err(Bad);
        };
        let object = self.allocate(0)?;
        self.get_mut(object)?.body = Body::Array {
            length: n as usize,
            items: Vec::with_capacity(n as usize),
        };
        Ok(object)
    }

    pub(super) fn clone_constants(&self, array: Value, ty: u16) -> Result<Vec<Value>> {
        let Body::Array { length, items } = &self.get(array)?.body else {
            return Err(Bad);
        };
        if *length != items.len() || !(1..=7).contains(length) {
            return Err(Bad);
        }
        for (index, &item) in items.iter().enumerate() {
            let object = self.get(item)?;
            if object.ty != ty
                || !matches!(object.body,Body::Constant{ordinal,..} if ordinal==index)
            {
                return Err(Bad);
            }
        }
        Ok(items.clone())
    }

    pub(super) fn append(&mut self, array: Value, index: Value, value: Value) -> Result<()> {
        let Body::Constant { ordinal, .. } = self.get(value)?.body else {
            return Err(Bad);
        };
        let Body::Array { length, items } = &mut self.get_mut(array)?.body else {
            return Err(Bad);
        };
        if ordinal != items.len() || index != Value::Int(ordinal as i32) || items.len() >= *length {
            return Err(Bad);
        }
        items.push(value);
        Ok(())
    }

    pub(super) fn publish(&mut self, field: u16, object: Value) -> Result<()> {
        let Some(&(id, None)) = self.active.last() else {
            return Err(Bad);
        };
        if self.statics.iter().any(|(_, f, _)| *f == field) {
            return Err(Bad);
        }
        match &self.get(object)?.body {
            Body::Instance | Body::Constant { .. } => {}
            Body::ThreadLocal(entries) if entries.is_empty() => {}
            Body::Map(entries) if entries.is_empty() => {}
            Body::Array { length, items } if items.len() == *length => {}
            _ => return Err(Bad),
        }
        self.statics.push((id, field, object));
        Ok(())
    }

    pub(super) fn read(&self, id: u16, field: u16) -> Result<Value> {
        if !self.ready(id) {
            return Err(Bad);
        }
        self.statics
            .iter()
            .find(|(m, f, _)| *m == id && *f == field)
            .map(|(_, _, v)| *v)
            .ok_or(Bad)
    }

    pub(super) fn verify(
        &self,
        id: u16,
        ty: u16,
        field: u16,
        labels: &[(u16, String)],
        pending: Option<(Value, u16)>,
    ) -> Result<(usize, usize, usize)> {
        let singleton = self.get(self.read(id, field)?)?;
        if !self.active.is_empty()
            || singleton.ty != ty
            || !matches!(singleton.body, Body::Instance)
        {
            return Err(Bad);
        }
        let mut fields = 0;
        let mut constants = 0;
        let mut arrays = 0;
        if let Some((object, ty)) = pending {
            let item = self.get(object)?;
            if item.ty != ty
                || !matches!(item.body, Body::Fresh)
                || !item.fields.is_empty()
                || self.index(object)? + 1 != self.items.len()
            {
                return Err(Bad);
            }
        }
        for (index, obj) in self.items.iter().enumerate() {
            fields += obj.fields.len();
            match &obj.body {
                Body::Fresh if pending.is_some() && index + 1 == self.items.len() => {}
                Body::Instance => {}
                Body::Constant { label, .. } if labels.iter().any(|(v, _)| v == label) => {
                    constants += 1
                }
                Body::Reference(v) if v.load(Ordering::Acquire) == 0 => {}
                Body::Weak(target) if !matches!(self.get(*target)?.body, Body::Fresh) => {}
                Body::List(items) if items.is_empty() => {}
                Body::List(items)
                    if self.parent.is_some_and(|(slot, item)| {
                        index == slot && items.as_slice() == [item]
                    }) => {}
                Body::Map(pairs) | Body::WeakMap(pairs) if pairs.is_empty() => {}
                Body::Map(pairs)
                    if self.indexed.is_some_and(|(slot, key, item)| {
                        index == slot && pairs.as_slice() == [(key, item)]
                    }) => {}
                Body::Array { length, items } if items.len() == *length => arrays += 1,
                _ => return Err(Bad),
            }
        }
        if constants != labels.len() {
            return Err(Bad);
        }
        Ok((self.items.len() - arrays, fields, constants))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_empty_collection_verifies_declared_arrays_and_aliases() {
        let mut h = Heap::for_configuration();
        h.enter(9, None).unwrap();
        assert!(h.empty_array(1, Value::Int(1)).is_err());
        assert!(h.empty_array(1, Value::Int(-1)).is_err());
        let first = h.empty_array(1, Value::Int(0)).unwrap();
        let second = h.empty_array(2, Value::Int(0)).unwrap();
        assert!(h.backing(second, 1).is_err());
        h.publish(11, first).unwrap();
        h.publish(12, second).unwrap();
        h.finish(9).unwrap();
        let set = h.allocate(3).unwrap();
        h.enter(10, Some(set)).unwrap();
        h.platform(3, "Ljava/lang/Object;", &[set]).unwrap();
        h.put(set, 13, first).unwrap();
        h.put(set, 14, second).unwrap();
        let check = |h: &Heap| h.empty_set(set, 9, [11, 12], [13, 14], [1, 2], 15);
        assert!(check(&h).is_err());
        h.put(set, 15, Value::Int(0)).unwrap();
        assert_eq!(check(&h), Ok(0));
        let other = h.empty_array(2, Value::Int(0)).unwrap();
        h.replace(set, 14, second, other).unwrap();
        assert!(check(&h).is_err());
        h.replace(set, 14, other, second).unwrap();
        h.replace(set, 15, Value::Int(0), Value::Int(1)).unwrap();
        assert!(check(&h).is_err());
    }
    #[test]
    fn provider_initialization_paint_and_thread_local_retain_distinct_native_state() {
        let mut h = Heap::for_configuration();
        h.enter(9, None).unwrap();
        let local = h.allocate(7).unwrap();
        assert!(h.publish(13, local).is_err());
        h.platform(7, "Ljava/lang/ThreadLocal;", &[local]).unwrap();
        h.publish(13, local).unwrap();
        assert!(h.empty_local(9, 13).is_err());
        h.finish(9).unwrap();
        h.empty_local(9, 13).unwrap();
        let paint = h.allocate(8).unwrap();
        assert!(h.set_paint_size(paint, Value::Int(0x41200000)).is_err());
        h.platform(8, "Landroid/text/TextPaint;", &[paint]).unwrap();
        assert!(h.set_paint_size(local, Value::Int(0x41200000)).is_err());
        assert!(h.paint_size(paint).is_err());
        h.set_paint_size(paint, Value::Int(0x41200000)).unwrap();
        for invalid in [
            local,
            Value::Int(0),
            Value::Int(-1),
            Value::Int(0x7f800000),
            Value::Int(0x7fc00000),
        ] {
            assert!(h.set_paint_size(paint, invalid).is_err());
            assert_eq!(h.paint_size(paint), Ok(0x41200000));
        }
    }
    #[test]
    fn provider_initialization_observer_keys_keep_identity_and_only_one_completed_entry() {
        let mut h = Heap::default();
        let list = h.allocate(10).unwrap();
        let table = h.allocate(11).unwrap();
        let first = h.allocate(12).unwrap();
        let second = h.allocate(12).unwrap();
        let entry = h.allocate(13).unwrap();
        h.platform(10, "Ljava/lang/Object;", &[list]).unwrap();
        h.platform(11, "Ljava/util/HashMap;", &[table]).unwrap();
        assert!(h.lookup_key(table, first).is_err());
        h.platform(12, "Ljava/lang/Object;", &[first]).unwrap();
        h.platform(12, "Ljava/lang/Object;", &[second]).unwrap();
        assert_eq!(h.lookup_key(table, first), Ok(None));
        assert!(h.insert_identity(table, first, entry).is_err());
        assert!(h.fresh_link(list, 3, entry).is_err());
        h.platform(13, "Ljava/lang/Object;", &[entry]).unwrap();
        h.fresh_link(list, 3, entry).unwrap();
        assert!(h.fresh_link(list, 3, first).is_err());
        h.fresh_link(list, 4, entry).unwrap();
        h.insert_identity(table, first, entry).unwrap();
        assert_eq!(h.lookup_key(table, first), Ok(Some(entry)));
        assert_eq!(h.lookup_key(table, second), Ok(None));
        assert!(h.insert_identity(table, first, entry).is_err());
        assert_eq!(h.member(list, 3, 13), Ok(entry));
        assert_eq!(h.member(list, 4, 13), Ok(entry));
    }

    #[test]
    fn provider_initialization_no_premature_singleton_or_cross_receiver_stores() {
        let mut h = Heap::default();
        h.begin(2, &[(3, 700)]).unwrap();
        let object = h.allocate(9).unwrap();
        assert!(h.publish(4, object).is_err());
        h.enter(8, Some(object)).unwrap();
        assert!(h.enter(8, Some(object)).is_err());
        assert!(h.finish(8).is_err());
        h.platform(1, "Ljava/lang/Object;", &[object]).unwrap();
        assert!(h.publish(4, object).is_err());
        assert!(h.platform(1, "Ljava/lang/Object;", &[object]).is_err());
        let other = h.allocate(6).unwrap();
        assert!(h.put(other, 5, object).is_err());
        assert!(h.put(object, 5, other).is_err());
        h.platform(6, "Ljava/lang/ref/WeakReference;", &[other, object])
            .unwrap();
        h.put(object, 5, other).unwrap();
        assert!(h.put(object, 5, other).is_err());
        h.finish(8).unwrap();
        h.publish(4, object).unwrap();
        assert!(h.publish(4, object).is_err());
        assert!(h.read(2, 4).is_err());
        h.finish(2).unwrap();
        h.enter(9, None).unwrap();
        h.finish(9).unwrap();
        assert!(h.read(9, 4).is_err());
        assert_eq!(h.read(2, 3), Ok(Value::Long(700)));
        assert_eq!(h.read(2, 4), Ok(object));
        assert_eq!(h.verify(2, 9, 4, &[], None), Ok((2, 1, 0)));
        let fresh = h.allocate(14).unwrap();
        assert!(h.verify(2, 9, 4, &[], None).is_err());
        assert!(h.verify(2, 9, 4, &[], Some((object, 9))).is_err());
        assert!(h.verify(2, 9, 4, &[], Some((fresh, 13))).is_err());
        assert_eq!(h.verify(2, 9, 4, &[], Some((fresh, 14))), Ok((3, 1, 0)));
        let second = h.allocate(14).unwrap();
        assert!(h.verify(2, 9, 4, &[], Some((fresh, 14))).is_err());
        assert!(h.verify(2, 9, 4, &[], Some((second, 14))).is_err());
        assert!(h.enter(2, None).is_err());
        assert!(Heap::default().read(2, 4).is_err());
    }
    #[test]
    fn provider_initialization_parent_stack_retains_one_returned_state_from_the_same_heap() {
        let mut h = Heap::default();
        let list = h.allocate(5).unwrap();
        h.platform(5, "Ljava/util/ArrayList;", &[list]).unwrap();
        let second = h.allocate(5).unwrap();
        h.platform(5, "Ljava/util/ArrayList;", &[second]).unwrap();
        let state = h.allocate(2).unwrap();
        h.enter(3, Some(state)).unwrap();
        h.platform(
            4,
            "Ljava/lang/Enum;",
            &[state, Value::String(7), Value::Int(0)],
        )
        .unwrap();
        assert!(h.push_parent(list, state, 2).is_err());
        h.finish(3).unwrap();
        assert!(h.only_parent(list).is_err());
        assert!(h.push_parent(list, state, 3).is_err());
        assert!(h.push_parent(list, second, 5).is_err());
        h.push_parent(list, state, 2).unwrap();
        assert_eq!(h.only_parent(list), Ok(state));
        assert_eq!(h.list_is_empty(list), Ok(false));
        assert!(h.push_parent(list, state, 2).is_err());
        assert!(h.push_parent(second, state, 2).is_err());
        assert!(h.only_parent(second).is_err());
        assert_eq!(h.parent_count(list), Ok(Value::Int(1)));
        assert!(h.pop_parent(list, Value::Int(-1), state).is_err());
        assert!(h.pop_parent(list, Value::Int(1), state).is_err());
        assert!(h.pop_parent(second, Value::Int(0), state).is_err());
        assert!(h.pop_parent(list, Value::Int(0), second).is_err());
        assert_eq!(h.only_parent(list), Ok(state));
        assert_eq!(h.pop_parent(list, Value::Int(0), state), Ok(state));
        assert_eq!(h.list_is_empty(list), Ok(true));
        assert!(h.pop_parent(list, Value::Int(0), state).is_err());
        h.push_parent(second, state, 2).unwrap();
        assert_eq!(h.only_parent(second), Ok(state));
    }

    #[test]
    fn provider_initialization_enum_array_requires_complete_ordinal_order() {
        let mut h = Heap::default();
        h.begin(1, &[]).unwrap();
        let mut values = Vec::new();
        for index in 0..2 {
            let value = h.allocate(2).unwrap();
            h.enter(3, Some(value)).unwrap();
            h.platform(
                4,
                "Ljava/lang/Enum;",
                &[value, Value::String(index), Value::Int(index as i32)],
            )
            .unwrap();
            h.finish(3).unwrap();
            values.push(value);
        }
        let a = h.array(Value::Int(2)).unwrap();
        assert!(h.append(a, Value::Int(0), values[1]).is_err());
        h.append(a, Value::Int(0), values[0]).unwrap();
        assert!(h.publish(4, a).is_err());
        assert!(h.append(a, Value::Int(0), values[0]).is_err());
        h.append(a, Value::Int(1), values[1]).unwrap();
        h.publish(4, a).unwrap();
        h.finish(1).unwrap();
        assert_eq!(h.read(1, 4), Ok(a));
        let mut primary = Heap::default();
        primary.begin_primary(1).unwrap();
        let other = primary.allocate(2).unwrap();
        assert!(h.get(other).is_err());
        assert!(primary.get(values[0]).is_err());
    }
}
