//! Keep only exact, whole-file inputs that mmap has already requested.
//! The ordinary mapper still owns permission checks and page installation.
//! No mutable view of retained source bytes crosses the user boundary.
use super::{Access, Arc, Bound, DENIED, IO, Member, Rc, Reader, Result, Store};
use crate::store::Bytes;

impl Bound {
    /// Open descriptors may survive a fork or an exec. Require the same
    /// stopped owner, immutable version and reader on every request. An
    /// exclusive directory grant has checked every input for this turn.
    pub(crate) fn full_mapping(
        &self,
        store: &Store,
        access: Option<&Access<'_>>,
        key: &str,
        member: &Member,
    ) -> Result<Bytes> {
        let i = self.plan.files.iter().position(|item| item.guest == key).ok_or(DENIED)?;
        let item = &self.plan.files[i];
        let reader = &self.readers[i];
        let original: Rc<dyn Reader> = reader.clone();
        if item.len <= 4096 || item.len != member.len || reader.checked_bytes().is_none()
            || !member.bound_to(key, &original) || !Arc::ptr_eq(&item.source, &reader.file.source)
            || store.modes.get(key) != Some(&0o444) || store.files.contains_key(key)
            || store.links.contains_key(key) || store.hardlinks.contains_key(key)
            || store.command_images.contains_key(key) || store.resolve(key)? != key
        {
            return Err(DENIED);
        }
        if let Access::Volume(fs) = access.ok_or(DENIED)? {
            self.check_main(fs)?;
            item.check(fs, self.plan.uid, false)?;
        }
        if !self.plan.main.current() || !reader.authorized() {
            return Err(IO);
        }
        if let Some(bytes) = reader.mapped.get() {
            if bytes.len() != item.len {
                return Err(IO);
            }
            #[cfg(feature = "source-resource-stats")]
            reader.mapping(item.len, 0);
            #[cfg(feature = "source-outcome")]
            reader.count(2, item.len as u64);
            return Ok(bytes.clone());
        }

        // Take one reference to the exact input allocation. Keep neither
        // page tails nor guest memory. Plan enforces MAX_DATA and MAX_SET.
        let bytes = member.pages(0, item.len as u64, 1)?.ok_or(DENIED)?;
        if bytes.len() != item.len || !self.plan.main.current() || !reader.authorized() {
            return Err(IO);
        }
        reader.mapped.set(bytes.clone()).map_err(|_| IO)?;
        Ok(bytes)
    }
}
