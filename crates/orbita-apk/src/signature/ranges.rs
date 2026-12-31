//! Read-only APK v2 checks for seekable sources. No installation or execution handle.
use super::{CHUNK, Digest, Invalid, Sha256, Signature, Vec, block_start, rolling, signer};
use crate::{Error, Info};

pub(super) const TRANSFER: usize = 64 * 1024;
// An additional memory bound for the whole block, including padding
// and any independent schemes. The existing v2 signer limit still applies.
const MAX_BLOCK: usize = 1024 * 1024;

/// Digests for one complete v2-verified byte sequence. These do not
/// establish the signer's real-world identity or grant launch authority.
#[derive(Debug, Eq, PartialEq)]
pub struct VerifiedSignature {
    /// SHA-256 of the DER certificate whose signature passed.
    pub certificate_sha256: [u8; 32],
    /// SHA-256 of the exact file bytes, including the signature block.
    pub file_sha256: [u8; 32],
}

/// An incomplete or rejected report never includes a fingerprint.
#[derive(Debug, Eq, PartialEq)]
pub enum SignatureError {
    /// The bounded APK parser or the source failed.
    Input(Error),
    /// The current APK v2 policy could not verify this package.
    Rejected(Signature),
}

impl core::fmt::Display for SignatureError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Input(e) => f.write_str(e.describe(false)),
            Self::Rejected(Signature::RsaSize(bits)) => write!(
                f,
                "APK v2 unverified, RSA {bits} bits outside the 2048–4096 policy"
            ),
            Self::Rejected(other) => write!(f, "APK v2 unverified, {other:?}"),
        }
    }
}

impl From<Signature> for SignatureError {
    fn from(reason: Signature) -> Self {
        Self::Rejected(reason)
    }
}

impl From<Error> for SignatureError {
    fn from(reason: Error) -> Self {
        Self::Input(reason)
    }
}

type Result<T> = core::result::Result<T, SignatureError>;

fn buffer(size: usize) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    data.try_reserve_exact(size).map_err(|_| Error::Limit)?;
    data.resize(size, 0);
    Ok(data)
}

// Both the static verifier and the installer preview use the same envelope
// limits, signer policy and corrected end record.
pub(super) struct Sections {
    start: usize,
    block: Vec<u8>,
    footer: [u8; 24],
    tail: Vec<u8>,
    pub(super) check: rolling::Check,
}

pub(super) fn sections(
    size: usize,
    zip: orbita_zip::Layout,
    mut exact: impl FnMut(usize, &mut [u8]) -> Result<()>,
) -> Result<Sections> {
    let mut footer = [0; 24];
    let end = zip.central.checked_sub(footer.len()).ok_or(Invalid)?;
    exact(end, &mut footer)?;
    let start = block_start(&footer, zip)?;
    if zip.central - start > MAX_BLOCK {
        return Err(Error::Limit.into());
    }
    let mut block = buffer(end - start)?;
    exact(start, &mut block)?;
    let (wanted, certificate) = signer(&block)?;
    let mut tail = buffer(size - zip.eocd)?;
    exact(zip.eocd, &mut tail)?;
    // The verifier adjusts the EOCD copy. Preserve the original for
    // the ordinary file digest, which also covers the signing block.
    let mut adjusted = buffer(tail.len())?;
    adjusted.copy_from_slice(&tail);
    let check = rolling::Check::with_tail(adjusted, zip, start, wanted, certificate)?;
    Ok(Sections {
        start,
        block,
        footer,
        tail,
        check,
    })
}

impl Signature {
    /// Verify one stable, seekable APK. The
    /// source must provide exactly the requested bytes, at most 64 KiB
    /// per call. A successful report requires reading all signed content.
    ///
    /// Uses the limits of [Info::manifest_report_at] and permits a signing
    /// block up to 1 MiB. The installer's signer policy still applies.
    /// Compare the returned file digest with the expected source digest
    /// before associating this result with any other report or file.
    pub fn verify_at(
        size: usize,
        read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<VerifiedSignature> {
        Self::verify_recording(size, false, read, |_| Ok(())).map(|(proof, _)| proof)
    }

    // The observer sees the exact bytes of the whole-file hash, in order.
    // Nothing recorded is usable until the Android v2 verdict succeeds.
    fn verify_recording(
        size: usize,
        sectors: bool,
        mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
        mut record: impl FnMut(&[u8]) -> Result<()>,
    ) -> Result<(VerifiedSignature, orbita_zip::Layout)> {
        // Release the metadata window before reading the signing block.
        // The v2 verifier and page checks fetch original bytes directly.
        let (_, zip) = Info::read_layout(size, &mut read, sectors)?;
        let mut exact = |mut at: usize, out: &mut [u8]| -> Result<()> {
            if at.checked_add(out.len()).is_none_or(|end| end > size) {
                return Err(Error::Storage.into());
            }
            for part in out.chunks_mut(TRANSFER) {
                if read(at, part) != Some(part.len()) {
                    return Err(Error::Storage.into());
                }
                at += part.len();
            }
            Ok(())
        };

        let Sections {
            start,
            block,
            footer,
            tail,
            mut check,
        } = sections(size, zip, &mut exact)?;
        let mut scratch = buffer(CHUNK.min(start.max(zip.eocd - zip.central)))?;
        let mut file = Sha256::new();
        let mut append = |bytes: &[u8]| {
            file.update(bytes);
            record(bytes)
        };
        let mut position = 0;
        let verdict = loop {
            let data = &mut scratch[..];
            let step = check.step_with(CHUNK, |at, len| -> Result<&[u8]> {
                if at == zip.central && position == start {
                    append(&block)?;
                    append(&footer)?;
                    position = zip.central;
                }
                if at != position {
                    return Err(Invalid.into());
                }
                let part = &mut data[..len];
                exact(at, part)?;
                append(part)?;
                position += part.len();
                Ok(part)
            })?;
            if let Some(verdict) = step {
                break verdict;
            }
        };
        let Signature::V2(certificate_sha256) = verdict else {
            return Err(verdict.into());
        };
        if position != zip.eocd {
            return Err(Invalid.into());
        }
        append(&tail)?;
        Ok((
            VerifiedSignature {
                certificate_sha256,
                file_sha256: file.finalize().into(),
            },
            zip,
        ))
    }
}

/// I/O and temporary page storage used by a successful signed selection.
/// These counters exclude ZIP bookkeeping, native stack, and DEX storage.
#[derive(Default, Debug, PartialEq, Eq)]
pub struct SignedReads {
    /// Exact source calls to read metadata and verify Android v2.
    pub verification_calls: usize,
    /// Physical bytes transferred during v2 verification, including metadata.
    pub verification_bytes: usize,
    /// Source calls for subsequent page checks, including the final reread.
    pub page_calls: usize,
    /// Actual physical bytes of these source calls, including cache misses.
    pub page_bytes: usize,
    /// Requested bytes delivered to ZIP after checking the signed pages.
    pub selected_bytes: usize,
    /// Complete verified pages delivered straight to the extraction buffer.
    #[cfg(test)]
    pub(crate) direct_bytes: usize,
    /// Number of original pages, with the final page possibly shorter.
    pub pages: usize,
    /// SHA-256 table capacity in bytes. Zero when comparing directly to
    /// an immutable, revocable OrbitaFS version already in memory.
    pub digest_bytes: usize,
    /// Allocated temporary page capacity. Released before returning a report.
    pub cache_bytes: usize,
}

// A source that can return different bytes always requires the table.
// An immutable OrbitaFS allocation can instead be compared byte for byte.
// Neither proof retains the payload or authorizes publication or entry.
pub(super) enum PageProof {
    Digests(Vec<[u8; 32]>),
    #[cfg(feature = "stream-launch")]
    Resident(orbita_fs::FileVersionWatch),
}

pub(crate) struct PageSeal {
    size: usize,
    proof: PageProof,
    layout: orbita_zip::Layout,
}

#[cfg(feature = "stream-launch")]
pub(crate) struct CheckedPages {
    verified: VerifiedSignature,
    stats: SignedReads,
    seal: PageSeal,
    modules: Option<alloc::boxed::Box<orbita_zip::AndroidModulePlan>>,
}

#[cfg(feature = "stream-launch")]
impl CheckedPages {
    pub(super) fn new(
        size: usize,
        layout: orbita_zip::Layout,
        proof: PageProof,
        verified: VerifiedSignature,
        mut stats: SignedReads,
        modules: Option<alloc::boxed::Box<orbita_zip::AndroidModulePlan>>,
    ) -> crate::Result<Self> {
        if size == 0 || size > orbita_zip::MAX_MANIFEST_REPORT {
            return Err(Error::Integrity);
        }
        stats.pages = size.div_ceil(TRANSFER);
        stats.digest_bytes = match &proof {
            PageProof::Digests(hashes) => {
                if hashes.len() != stats.pages {
                    return Err(Error::Integrity);
                }
                hashes.capacity() * core::mem::size_of::<[u8; 32]>()
            }
            PageProof::Resident(watch) => {
                if watch
                    .open()
                    .and_then(|view| view.with_bytes(<[u8]>::len))
                    .map_err(|_| Error::Changed)?
                    != size
                {
                    return Err(Error::Changed);
                }
                0
            }
        };
        Ok(Self {
            verified,
            stats,
            modules,
            seal: PageSeal {
                size,
                proof,
                layout,
            },
        })
    }
}

impl PageSeal {
    fn check(
        &self,
        index: usize,
        cache: &mut [u8],
        mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> crate::Result<usize> {
        let start = index
            .checked_mul(TRANSFER)
            .filter(|&at| at < self.size)
            .ok_or(Error::Storage)?;
        let len = TRANSFER.min(self.size - start);
        let part = cache.get_mut(..len).ok_or(Error::Storage)?;
        let mut load = || {
            if read(start, part) == Some(len) {
                Ok(())
            } else {
                Err(Error::Storage)
            }
        };
        let same = match &self.proof {
            PageProof::Digests(hashes) => {
                let expected = hashes.get(index).ok_or(Error::Storage)?;
                load()?;
                Sha256::digest(&*part).as_slice() == expected
            }
            #[cfg(feature = "stream-launch")]
            PageProof::Resident(watch) => {
                // Open only the allocation watched during the v2 scan.
                // A rename, logout or replacement also revokes this view
                // if it happens during the caller's read.
                let version = watch.open().map_err(|_| Error::Changed)?;
                load()?;
                version
                    .with_bytes(|bytes| {
                        bytes.len() == self.size && bytes.get(start..start + len) == Some(&*part)
                    })
                    .map_err(|_| Error::Changed)?
            }
        };
        if !same {
            return Err(Error::Changed);
        }
        Ok(len)
    }
}

#[cfg(any(test, feature = "stream-launch"))]
#[cfg(feature = "storage")]
impl PageSeal {
    pub(crate) fn size(&self) -> usize {
        self.size
    }

    pub(crate) fn layout(&self) -> orbita_zip::Layout {
        self.layout
    }

    // Validate the entire signed page even for a one-byte request. No
    // speculative reads, page retention or allocation proportional to APK size.
    pub(crate) fn read_exact_at(
        &self,
        mut at: usize,
        mut out: &mut [u8],
        mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> crate::Result<()> {
        if at.checked_add(out.len()).is_none_or(|end| end > self.size) {
            return Err(Error::Storage);
        }
        if out.is_empty() {
            return Ok(());
        }
        // Complete pages of an installed file, including a short last
        // page, need no throwaway 64 KiB buffer. The caller still checks
        // the source and receipt before and after this exact transfer.
        if at.is_multiple_of(TRANSFER) && out.len() == TRANSFER.min(self.size - at) {
            return self
                .check(at / TRANSFER, out, read)
                .map(|_| ())
                .inspect_err(|_| out.fill(0));
        }
        let mut scratch = buffer(TRANSFER.min(self.size)).map_err(|_| Error::Limit)?;
        while !out.is_empty() {
            let n = self.check(at / TRANSFER, &mut scratch, &mut read)?;
            let offset = at % TRANSFER;
            let take = out.len().min(n - offset);
            out[..take].copy_from_slice(&scratch[offset..offset + take]);
            at += take;
            out = &mut out[take..];
        }
        Ok(())
    }
}

struct Pages<F> {
    reader: F,
    seal: PageSeal,
    cache: Vec<u8>,
    page: Option<usize>,
    stats: SignedReads,
}

impl<F: FnMut(usize, &mut [u8]) -> Option<usize>> Pages<F> {
    fn verify(size: usize, mut reader: F) -> Result<(Self, VerifiedSignature)> {
        if size == 0 || size > orbita_zip::MAX_MANIFEST_REPORT {
            return Err(Error::Limit.into());
        }
        let count = size.div_ceil(TRANSFER);
        let mut hashes: Vec<[u8; 32]> = Vec::new();
        hashes.try_reserve_exact(count).map_err(|_| Error::Limit)?;
        let mut stats = SignedReads::default();
        let mut page = Sha256::new();
        let mut consumed = 0usize;
        let (verified, layout) = Signature::verify_recording(
            size,
            cfg!(feature = "startup-probe-usb") && size > orbita_zip::MAX_INDEX,
            |at, out| {
                stats.verification_bytes += out.len();
                stats.verification_calls += 1;
                reader(at, out)
            },
            |mut input| {
                if input.len() > size - consumed {
                    return Err(Invalid.into());
                }
                while !input.is_empty() {
                    let take = input.len().min(TRANSFER - consumed % TRANSFER);
                    page.update(&input[..take]);
                    consumed += take;
                    input = &input[take..];
                    if consumed.is_multiple_of(TRANSFER) || consumed == size {
                        hashes.push(core::mem::take(&mut page).finalize().into());
                    }
                }
                Ok(())
            },
        )?;
        if consumed != size || hashes.len() != count {
            return Err(Invalid.into());
        }
        let cache = buffer(TRANSFER.min(size))?;
        stats.pages = count;
        stats.digest_bytes = hashes.capacity() * core::mem::size_of::<[u8; 32]>();
        stats.cache_bytes = cache.capacity();
        Ok((
            Self {
                reader,
                seal: PageSeal {
                    size,
                    proof: PageProof::Digests(hashes),
                    layout,
                },
                cache,
                page: None,
                stats,
            },
            verified,
        ))
    }

    fn load(&mut self, index: usize, direct: Option<&mut [u8]>) -> crate::Result<()> {
        // Adversarial central-directory ordering must not amplify tiny
        // header requests into an unlimited series of full-page rereads.
        if self.stats.page_calls >= 2 * self.seal.size.div_ceil(TRANSFER) + 32 {
            return Err(Error::Limit);
        }
        self.page = None;
        let cached = direct.is_none();
        let target = direct.unwrap_or(&mut self.cache);
        // A failed or changed transfer must not expose unauthenticated
        // bytes in the decoder's destination, even after a short read.
        let n = self
            .seal
            .check(index, target, &mut self.reader)
            .inspect_err(|_| target.fill(0))?;
        self.stats.page_calls += 1;
        self.stats.page_bytes += n;
        #[cfg(test)]
        if !cached {
            self.stats.direct_bytes += n;
        }
        self.page = cached.then_some(index);
        Ok(())
    }

    fn read(&mut self, mut at: usize, mut out: &mut [u8]) -> crate::Result<()> {
        if at
            .checked_add(out.len())
            .is_none_or(|end| end > self.seal.size)
        {
            return Err(Error::Storage);
        }
        self.stats.selected_bytes += out.len();
        // Only an entire uncached page can serve as its own staging
        // buffer. Never carry a pointer to an output across requests.
        if out.len() == TRANSFER && at.is_multiple_of(TRANSFER) && self.page != Some(at / TRANSFER)
        {
            return self.load(at / TRANSFER, Some(out));
        }
        while !out.is_empty() {
            let index = at / TRANSFER;
            if self.page != Some(index) {
                self.load(index, None)?
            }
            let offset = at % TRANSFER;
            let take = out.len().min(TRANSFER - offset);
            out[..take].copy_from_slice(&self.cache[offset..offset + take]);
            at += take;
            out = &mut out[take..];
        }
        Ok(())
    }
}

pub(crate) fn primary(
    size: usize,
    read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
) -> Result<(VerifiedSignature, SignedReads, orbita_zip::AndroidPrimary)> {
    let (mut pages, verified) = Pages::verify(size, read)?;
    let mut error = None;
    let selected = orbita_zip::AndroidPrimary::read_at(size, |at, out| {
        if error.is_some() {
            return None;
        }
        match pages.read(at, out) {
            Ok(()) => Some(out.len()),
            Err(e) => {
                error = Some(e);
                None
            }
        }
    });
    if let Some(e) = error {
        return Err(e.into());
    }
    let selected = selected.map_err(Error::from)?;
    if selected.layout != pages.seal.layout {
        return Err(Error::Changed.into());
    }
    // Even fully cached selections must observe a revoked source before
    // publishing the snapshot. No code or offsets borrow this reader.
    pages.load(pages.stats.pages - 1, None)?;
    Ok((verified, pages.stats, selected))
}

/// No DEX bytes or signer identity escape until both passes and a final
/// revalidation of the backing source have succeeded.
pub(crate) trait ModuleReview: Sized {
    // Only Application linking can retain provider resource locations.
    const PROVIDERS: bool = false;
    fn providers(&mut self, _manifest: &[u8], _index: Option<orbita_zip::AndroidProviderFiles>) {}
    fn manifest(info: Info) -> crate::Result<Self>;
    fn index(&mut self, number: usize, bytes: &[u8], capacity: usize) -> crate::Result<()>;
    fn index_members<F: FnMut(usize, &mut [u8]) -> Option<usize>>(
        &mut self,
        members: orbita_zip::AndroidModules<F>,
    ) -> crate::Result<Option<orbita_zip::AndroidDex<F, 32>>> {
        members
            .scan(|file, body, capacity| self.index(file, body, capacity))
            .map(Some)
    }
    fn select(&mut self) -> crate::Result<u32>;
    fn inspect(&mut self, number: usize, bytes: &[u8], capacity: usize) -> crate::Result<()>;
}

pub(crate) fn modules<T: ModuleReview>(
    size: usize,
    read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
) -> Result<(VerifiedSignature, SignedReads, T)> {
    modules_with(size, read, T::manifest)
}

// Supply bounded selection criteria to one review, only after the complete
// APK and the manifest page have passed the same checks as modules().
pub(crate) fn modules_with<T: ModuleReview>(
    size: usize,
    read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    manifest_review: impl FnOnce(Info) -> crate::Result<T>,
) -> Result<(VerifiedSignature, SignedReads, T)> {
    let (verified, stats, review, _) = sealed_modules(size, read, manifest_review)?;
    Ok((verified, stats, review))
}

pub(crate) fn sealed_modules<T: ModuleReview>(
    size: usize,
    read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    manifest_review: impl FnOnce(Info) -> crate::Result<T>,
) -> Result<(VerifiedSignature, SignedReads, T, PageSeal)> {
    let (pages, verified) = Pages::verify(size, read)?;
    scan_modules(pages, verified, None, manifest_review)
}

#[cfg(feature = "stream-launch")]
pub(crate) fn checked_modules<T: ModuleReview>(
    checked: CheckedPages,
    read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    manifest_review: impl FnOnce(Info) -> crate::Result<T>,
) -> Result<(VerifiedSignature, SignedReads, T, PageSeal)> {
    let CheckedPages {
        verified,
        mut stats,
        seal,
        modules,
    } = checked;
    let cache = buffer(TRANSFER.min(seal.size))?;
    stats.cache_bytes = cache.capacity();
    let pages = Pages {
        reader: read,
        seal,
        cache,
        page: None,
        stats,
    };
    scan_modules(pages, verified, modules, manifest_review)
}

fn scan_modules<T: ModuleReview>(
    mut pages: Pages<impl FnMut(usize, &mut [u8]) -> Option<usize>>,
    verified: VerifiedSignature,
    modules: Option<alloc::boxed::Box<orbita_zip::AndroidModulePlan>>,
    manifest_review: impl FnOnce(Info) -> crate::Result<T>,
) -> Result<(VerifiedSignature, SignedReads, T, PageSeal)> {
    let size = pages.seal.size;
    let layout = pages.seal.layout;
    let mut error = None;
    let result = (|| -> crate::Result<T> {
        if modules.is_some() {
            // The plan is private to the v2 proof. Revalidate the entire
            // central directory and EOCD against that proof on this
            // medium. Every manifest and DEX page still uses Pages::read.
            for page in layout.central / TRANSFER..pages.stats.pages {
                pages.load(page, None)?;
            }
        }
        let read = |at, out: &mut [u8]| {
            if error.is_some() {
                return None;
            }
            match pages.read(at, out) {
                Ok(()) => Some(out.len()),
                Err(e) => {
                    error = Some(e);
                    None
                }
            }
        };
        let (manifest, mut members, current) = if let Some(modules) = modules {
            modules.resume(size, layout, read)?
        } else if T::PROVIDERS {
            orbita_zip::AndroidModules::with_provider_files(size, read)?
        } else {
            orbita_zip::AndroidModules::open(size, read)?
        };
        if current != layout {
            return Err(Error::Changed);
        }
        let mut review = manifest_review(Info::manifest(&manifest)?)?;
        review.providers(&manifest, members.take_provider_files());
        drop(manifest);
        let reader = review.index_members(members)?;
        let mut selected = review.select()?;
        if let Some(mut reader) = reader {
            for file in 1..=reader.files() {
                if selected & 1 != 0 {
                    let body = reader.take(file)?;
                    review.inspect(file, &body, body.capacity())?;
                }
                selected >>= 1;
            }
        }
        if selected != 0 {
            return Err(Error::Multidex);
        }
        Ok(review)
    })();
    if let Some(e) = error {
        return Err(e.into());
    }
    let review = result?;
    pages.load(pages.stats.pages - 1, None)?;
    Ok((verified, pages.stats, review, pages.seal))
}

#[cfg(test)]
mod tests;
