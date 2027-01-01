//! A fixed executor starts with a thread factory and an empty queue. No
//! worker is created until the application actually submits a Runnable.
use super::*;
pub(super) struct Pool {
    limit: usize,
    factory: Value,
    workers: Vec<Value>,
    queue: Vec<Value>,
}

impl Heap {
    pub(in super::super) fn set_stem(
        &mut self,
        ty: u16,
        field: u16,
        label: u16,
        name: &str,
    ) -> Result<()> {
        let value = (ty, field, Value::String(label), String::from(name));
        if self.stem.as_ref().is_some_and(|v| v != &value) {
            return Err(Bad);
        }
        self.stem = Some(value);
        Ok(())
    }
    pub(in super::super) fn create_pool(
        &mut self,
        service: u16,
        ty: u16,
        args: &[Value],
    ) -> Result<Value> {
        let &[Value::Int(n @ 1..=7), factory] = args else {
            return Err(Bad);
        };
        let object = self.get(factory)?;
        if object.ty != ty
            || !matches!(object.body, Body::Instance)
            || !self.stem.as_ref().is_some_and(|(t, _, _, _)| *t == ty)
            || self.active.iter().any(|(_, r)| *r == Some(factory))
            || self.items.iter().any(|o| matches!(o.body, Body::Pool(_)))
        {
            return Err(Bad);
        }
        let handle = self.allocate(service)?;
        self.get_mut(handle)?.body = Body::Pool(Pool {
            limit: n as usize,
            factory,
            workers: Vec::new(),
            queue: Vec::new(),
        });
        Ok(handle)
    }

    pub(in super::super) fn initialized_instance(&self, value: Value, ty: u16) -> Result<()> {
        let object = self.get(value)?;
        if object.ty != ty || !matches!(object.body, Body::Instance) || !self.active.is_empty() {
            return Err(Bad);
        }
        Ok(())
    }

    pub(in super::super) fn pool_status(
        &self,
        service: u16,
        ty: u16,
    ) -> Result<(usize, usize, usize, i32)> {
        let pool = self
            .items
            .iter()
            .find_map(|o| match &o.body {
                Body::Pool(p) if o.ty == service => Some(p),
                _ => None,
            })
            .ok_or(Bad)?;
        self.initialized_instance(pool.factory, ty)?;
        let factory = self.get(pool.factory)?;
        let counter = factory
            .fields
            .iter()
            .find_map(|(_, v)| match self.get(*v).ok().map(|o| &o.body) {
                Some(Body::Integer(n)) => Some(n.load(Ordering::Acquire)),
                _ => None,
            })
            .ok_or(Bad)?;
        Ok((pool.limit, pool.workers.len(), pool.queue.len(), counter))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn provider_initialization_fixed_pool_waits_for_factory_constructor_and_first_task() {
        let mut heap = Heap::default();
        heap.begin_executors(1).unwrap();
        let factory = heap.allocate(8).unwrap();
        heap.set_stem(8, 7, 6, "worker_%d").unwrap();
        heap.enter(2, Some(factory)).unwrap();
        heap.platform(3, "Ljava/lang/Object;", &[factory]).unwrap();
        let n = heap.allocate(5).unwrap();
        heap.platform(
            5,
            "Ljava/util/concurrent/atomic/AtomicInteger;",
            &[n, Value::Int(9)],
        )
        .unwrap();
        heap.put(factory, 4, n).unwrap();
        let args = [Value::Int(4), factory];
        assert!(heap.create_pool(10, 8, &args).is_err());
        heap.finish(2).unwrap();
        assert!(heap.create_pool(10, 8, &[Value::Int(0), factory]).is_err());
        assert!(heap.create_pool(10, 9, &args).is_err());
        heap.create_pool(10, 8, &args).unwrap();
        heap.finish(1).unwrap();
        assert_eq!(heap.pool_status(10, 8), Ok((4, 0, 0, 9)));
        assert!(heap.pool_status(10, 9).is_err());
    }
}
