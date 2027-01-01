//! Reuse whole files only after an authenticated open or a full mapping.
//! The ordinary mapper still owns permission checks and page installation.
//! No mutable view of retained source bytes crosses the user boundary.
use super::{Access, Arc, Bound, DENIED, IO, Member, Rc, Reader, Result, Store};
#[cfg(feature = "source-resource-reuse")]
use crate::store::Bytes;

#[cfg(all(feature = "source-resource-reuse", not(feature = "tools")))]
mod retained;

impl Bound {
    /// Open descriptors may survive a fork or an exec. Require the same
    /// stopped owner, immutable version and reader on every request. An
    /// exclusive directory grant has checked every input for this turn.
    pub(super) fn bound_reader(
        &self,
        store: &Store,
        access: Option<&Access<'_>>,
        key: &str,
        member: &Member,
    ) -> Result<&super::Data> {
        let i = self.plan.files.iter().position(|item| item.guest == key).ok_or(DENIED)?;
        self.reader_at(store, access, i, member)
    }

    fn reader_at(
        &self,
        store: &Store,
        access: Option<&Access<'_>>,
        i: usize,
        member: &Member,
    ) -> Result<&super::Data> {
        let item = &self.plan.files[i];
        let key = item.guest.as_str();
        let reader = &self.readers[i];
        let original: Rc<dyn Reader> = reader.clone();
        if item.len != member.len || reader.checked_bytes().is_none()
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
        Ok(reader)
    }

    #[cfg(feature = "source-resource-reuse")]
    pub(crate) fn full_mapping(
        &self,
        store: &Store,
        access: Option<&Access<'_>>,
        key: &str,
        member: &Member,
    ) -> Result<Bytes> {
        if member.len <= 4096 {
            return Err(DENIED);
        }
        let reader = self.bound_reader(store, access, key, member)?;
        if let Some(bytes) = reader.mapped.get() {
            if bytes.len() != member.len {
                return Err(IO);
            }
            #[cfg(feature = "source-resource-stats")]
            reader.mapping(member.len, 0);
            #[cfg(feature = "source-outcome")]
            reader.count(2, member.len as u64);
            return Ok(bytes.clone());
        }

        // Take one reference to the exact input allocation. Keep neither
        // page tails nor guest memory. Plan enforces MAX_DATA and MAX_SET.
        let bytes = member.pages(0, member.len as u64, 1)?.ok_or(DENIED)?;
        if bytes.len() != member.len || !self.plan.main.current() || !reader.authorized() {
            return Err(IO);
        }
        reader.mapped.set(bytes.clone()).map_err(|_| IO)?;
        Ok(bytes)
    }
}
