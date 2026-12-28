//! Host-only, read-only APK v2 checks. No installation or execution handle.
use super::{CHUNK, Digest, Invalid, Sha256, Signature, Vec, block_start, rolling, signer};
use crate::{Error, Info};

const TRANSFER: usize = 64 * 1024;
// An additional host memory bound for the whole block, including padding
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

/// An incomplete or rejected host report never includes a fingerprint.
#[derive(Debug, Eq, PartialEq)]
pub enum SignatureError {
    /// The bounded APK parser or the source failed.
    Input(Error),
    /// The current APK v2 policy could not verify this package.
    Rejected(Signature),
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

impl Signature {
    /// Verify one stable, seekable APK on a Unix or Windows host. The
    /// source must provide exactly the requested bytes, at most 64 KiB
    /// per call. A successful report requires reading all signed content.
    ///
    /// Uses the limits of [Info::manifest_report_at] and permits a signing
    /// block up to 1 MiB. The installer's signer policy still applies.
    /// Compare the returned file digest with the expected source digest
    /// before associating this result with any other report or file.
    pub fn verify_at(
        size: usize,
        mut read: impl FnMut(usize, &mut [u8]) -> Option<usize>,
    ) -> Result<VerifiedSignature> {
        let (_, zip) = Info::report_layout_at(size, &mut read)?;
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
        let mut check = rolling::Check::with_tail(adjusted, zip, start, wanted, certificate)?;
        let mut scratch = buffer(CHUNK.min(start.max(zip.eocd - zip.central)))?;
        let mut file = Sha256::new();
        let mut position = 0;
        let verdict = loop {
            let data = &mut scratch[..];
            let step = check.step_with(CHUNK, |at, len| -> Result<&[u8]> {
                if at == zip.central && position == start {
                    file.update(&block);
                    file.update(footer);
                    position = zip.central;
                }
                if at != position {
                    return Err(Invalid.into());
                }
                let part = &mut data[..len];
                exact(at, part)?;
                file.update(&*part);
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
        file.update(&tail);
        Ok(VerifiedSignature {
            certificate_sha256,
            file_sha256: file.finalize().into(),
        })
    }
}
