//! Read Android's APK Signature Scheme v2 envelope. Only package framing
//! lives here. WebPKI reads the certificate and RustCrypto verifies RSA
//! or ECDSA as well as the content hashes. The signed content uses the Android v2 chunk format:
//! <https://source.android.com/docs/security/features/apksigning/v2>
//!
//! A matching self-signed certificate is an identity for updates, never
//! proof that an author has a particular human name or is trustworthy.

use alloc::vec::Vec;
use orbita_zip::Layout;
use rsa::{
    RsaPublicKey, pkcs1v15, pkcs8::DecodePublicKey, pss, signature::Verifier,
    traits::PublicKeyParts,
};
use rustls_pki_types::CertificateDer;
use sha2::{Digest, Sha256, Sha512};
use webpki::EndEntityCert;

/// Outcome for precisely one immutable APK, not a trust-store assertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signature {
    /// The v2 signature and every Android content digest passed. The value
    /// is SHA-256 of the DER signing certificate, not the public key alone.
    V2([u8; 32]),
    /// No v2 scheme. This includes APKs with only JAR/v1 signatures.
    NoV2,
    /// The signer set, scheme or algorithm is outside the supported subset.
    Unsupported,
    /// The declared RSA key length is outside the installer's policy. This
    /// is an unverified claim, never a signer identity or a verified APK.
    RsaSize(usize),
    /// The signature, certificate, block or signed content was inconsistent.
    Invalid,
}

const MAGIC: &[u8; 16] = b"APK Sig Block 42";
const V2: u32 = 0x7109871a;
const V3: u32 = 0xf05368c0;
const STRIPPING_PROTECTION: u32 = 0xbeeff00d;
const RSA_PSS_SHA256: u32 = 0x0101;
const RSA_PSS_SHA512: u32 = 0x0102;
const RSA_PKCS1_SHA256: u32 = 0x0103;
const RSA_PKCS1_SHA512: u32 = 0x0104;
const ECDSA_SHA256: u32 = 0x0201;
const CHUNK: usize = 1024 * 1024;
const MAX_PAIRS: usize = 64;
const MAX_SIGNER: usize = 128 * 1024;

use Signature::{Invalid, Unsupported};
type Result<T> = core::result::Result<T, Signature>;

struct Input<'a>(&'a [u8]);
impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (data, tail) = self.0.split_at_checked(n).ok_or(Invalid)?;
        self.0 = tail;
        Ok(data)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| Invalid)?,
        ))
    }

    fn size64(&mut self) -> Result<usize> {
        let n = u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| Invalid)?);
        usize::try_from(n).map_err(|_| Invalid)
    }

    fn field(&mut self) -> Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }

    fn end(&self) -> Result<()> {
        self.0.is_empty().then_some(()).ok_or(Invalid)
    }

    fn single(&mut self) -> Result<&'a [u8]> {
        let mut values = Input(self.field()?);
        let data = values.field()?;
        // Never silently ignore extra signers or choose a weaker algorithm.
        if !values.0.is_empty() {
            return Err(Unsupported);
        }
        Ok(data)
    }
}

mod preview;
mod ranges;
mod rolling;
pub use preview::Preview;
#[cfg(feature = "stream-launch")]
pub use preview::{PreviewContent, PreviewDigest, PreviewScan};
#[cfg(any(test, feature = "stream-launch"))]
pub(crate) use ranges::PageSeal;
#[cfg(any(
    test,
    all(
        feature = "startup-probe",
        any(target_os = "uefi", all(target_os = "none", target_arch = "aarch64"))
    )
))]
pub(crate) use ranges::sealed_modules;
#[cfg(feature = "stream-launch")]
pub(crate) use ranges::{CheckedPages, checked_modules};
pub(crate) use ranges::{ModuleReview, modules, modules_with, primary};
pub use ranges::{SignatureError, SignedReads, VerifiedSignature};

pub(super) fn verify(bytes: &[u8], zip: Layout) -> Signature {
    let mut check = match inspect(bytes, zip) {
        Ok(check) => check,
        Err(reason) => return reason,
    };
    loop {
        if let Some(result) = check.step(bytes) {
            return result;
        }
    }
}

fn inspect(bytes: &[u8], zip: Layout) -> Result<rolling::Check> {
    let prefix = bytes.get(..zip.central).ok_or(Invalid)?;
    let footer = zip.central.saturating_sub(24);
    let start = block_start(&prefix[footer..], zip)?;
    let (wanted, certificate) = signer(&prefix[start..footer])?;
    rolling::Check::new(bytes, zip, start, wanted, certificate)
}

fn block_start(footer: &[u8], zip: Layout) -> Result<usize> {
    if !footer.ends_with(MAGIC) {
        return Err(Signature::NoV2);
    }
    if footer.len() != 24 {
        return Err(Invalid);
    }
    let size = Input(footer).size64()?;
    let start = zip
        .central
        .checked_sub(size)
        .and_then(|pos| pos.checked_sub(8))
        .ok_or(Invalid)?;
    // Every byte of each unpacked member must be inside the signed input.
    if start < zip.records_end || start > zip.central.checked_sub(24).ok_or(Invalid)? {
        return Err(Invalid);
    }
    Ok(start)
}

// Both transports pass precisely the bytes between the first length
// field (included) and the footer (excluded) to the same v2 parser.
fn signer(block: &[u8]) -> Result<(&[u8], [u8; 32])> {
    let mut pairs = Input(block);
    // The declared size includes the 24-byte footer and excludes the
    // initial 8-byte length. The footer already fixed this slice's bounds.
    if pairs.size64()? != block.len().checked_add(16).ok_or(Invalid)? {
        return Err(Invalid);
    }
    let mut v2 = None;
    let mut v3 = false;
    let mut count = 0;
    while !pairs.0.is_empty() {
        count += 1;
        if count > MAX_PAIRS {
            return Err(Unsupported);
        }
        let length = pairs.size64()?;
        let mut pair = Input(pairs.take(length)?);
        match pair.u32()? {
            V2 => {
                if v2.replace(pair.0).is_some() {
                    return Err(Invalid);
                }
            }
            V3 => {
                if v3 || pair.0.is_empty() {
                    return Err(Invalid);
                }
                v3 = true;
            }
            _ => {} // Other schemes and padding have independent identifiers.
        }
    }

    let Some(v2) = v2 else {
        return Err(if v3 { Unsupported } else { Signature::NoV2 });
    };
    if v2.len() > MAX_SIGNER {
        return Err(Unsupported);
    }
    let mut block = Input(v2);
    let mut signer = Input(block.single()?);
    block.end()?;
    let signed = signer.field()?;
    let mut signature = Input(signer.single()?);
    let spki = signer.field()?;
    signer.end()?;
    let scheme = signature.u32()?;
    let sig = signature.field()?;
    signature.end()?;
    let mut data = Input(signed);
    let mut digest = Input(data.single()?);
    let leaf = data.single()?;
    let attrs = data.field()?;
    // Android apksig writes one optional empty, length-prefixed extension.
    if data.0 != [0; 4] {
        data.end()?;
    }
    if digest.u32()? != scheme {
        return Err(Invalid);
    }
    let wanted = digest.field()?;
    digest.end()?;
    let hash_len = match scheme {
        RSA_PSS_SHA256 | RSA_PKCS1_SHA256 | ECDSA_SHA256 => 32,
        RSA_PSS_SHA512 | RSA_PKCS1_SHA512 => 64,
        _ => return Err(Unsupported),
    };
    if wanted.len() != hash_len || spki.len() > 1024 || leaf.len() > 16 * 1024 {
        return Err(Invalid);
    }
    let der = CertificateDer::from(leaf);
    let cert_key = match EndEntityCert::try_from(&der) {
        Ok(cert) => cert.subject_public_key_info(),
        Err(webpki::Error::UnsupportedCertVersion) => {
            // Older Android packages use X.509 v1 certificates even with
            // APK v2. WebPKI exposes its v1 parser only via this extractor.
            // Read the DER key and discard the temporary object. No trust
            // anchor is registered, and nothing here configures TLS.
            let fields = webpki::anchor_from_trusted_cert(&der).map_err(|_| Invalid)?;
            webpki::spki_for_anchor(&fields)
        }
        Err(webpki::Error::UnsupportedCriticalExtension) => return Err(Unsupported),
        Err(_) => return Err(Invalid),
    };
    if cert_key.as_ref() != spki {
        return Err(Invalid);
    }
    if scheme == ECDSA_SHA256 {
        verify_p256(spki, signed, sig)?;
    } else {
        verify_rsa(scheme, spki, signed, sig)?;
    }
    attributes(attrs, v3)?;
    Ok((wanted, Sha256::digest(leaf).into()))
}

// Android's 0x0201 algorithm is DER-encoded ECDSA over SHA-256.
// RustCrypto decodes and validates SPKI, curve, point and DER signature.
fn verify_p256(spki: &[u8], signed: &[u8], sig: &[u8]) -> Result<()> {
    use p256::{
        NistP256, ecdsa,
        elliptic_curve::ALGORITHM_OID,
        pkcs8::{AssociatedOid, SubjectPublicKeyInfoRef},
    };
    let info = SubjectPublicKeyInfoRef::try_from(spki).map_err(|_| Invalid)?;
    info.algorithm
        .assert_algorithm_oid(ALGORITHM_OID)
        .map_err(|_| Invalid)?;
    if info.algorithm.parameters_oid().map_err(|_| Invalid)? != NistP256::OID {
        return Err(Unsupported);
    }
    let key = ecdsa::VerifyingKey::from_public_key_der(spki).map_err(|_| Invalid)?;
    let proof = ecdsa::Signature::from_der(sig).map_err(|_| Invalid)?;
    key.verify(signed, &proof).map_err(|_| Invalid)
}

fn verify_rsa(scheme: u32, spki: &[u8], signed: &[u8], sig: &[u8]) -> Result<()> {
    let key = RsaPublicKey::from_public_key_der(spki).map_err(|_| Invalid)?;
    let bits = key.n().bits();
    if !(2048..=4096).contains(&bits) {
        return Err(Signature::RsaSize(bits));
    }
    if sig.len() != key.size() {
        return Err(Invalid);
    }
    match scheme {
        RSA_PKCS1_SHA256 => {
            let proof = pkcs1v15::Signature::try_from(sig).map_err(|_| Invalid)?;
            pkcs1v15::VerifyingKey::<Sha256>::new(key)
                .verify(signed, &proof)
                .map_err(|_| Invalid)?;
        }
        RSA_PKCS1_SHA512 => {
            let proof = pkcs1v15::Signature::try_from(sig).map_err(|_| Invalid)?;
            pkcs1v15::VerifyingKey::<Sha512>::new(key)
                .verify(signed, &proof)
                .map_err(|_| Invalid)?;
        }
        RSA_PSS_SHA512 => {
            let proof = pss::Signature::try_from(sig).map_err(|_| Invalid)?;
            pss::VerifyingKey::<Sha512>::new(key)
                .verify(signed, &proof)
                .map_err(|_| Invalid)?;
        }
        RSA_PSS_SHA256 => {
            let proof = pss::Signature::try_from(sig).map_err(|_| Invalid)?;
            pss::VerifyingKey::<Sha256>::new(key)
                .verify(signed, &proof)
                .map_err(|_| Invalid)?;
        }
        _ => return Err(Unsupported),
    }
    Ok(())
}

fn attributes(raw: &[u8], v3: bool) -> Result<()> {
    let mut attributes = Input(raw);
    let mut protected = false;
    for _ in 0..MAX_PAIRS {
        if attributes.0.is_empty() {
            return Ok(());
        }
        let mut attr = Input(attributes.field()?);
        if attr.u32()? == STRIPPING_PROTECTION {
            if protected || !v3 || attr.u32()? != 3 {
                return Err(Invalid);
            }
            attr.end()?;
            protected = true;
        }
    }
    Err(Unsupported)
}

// Independent, contiguous implementation for cross-checks against the
// resumable verifier in tests. Production uses just one verifier.
#[cfg(test)]
fn content<D: Digest>(bytes: &[u8], zip: Layout, start: usize) -> Result<sha2::digest::Output<D>> {
    let mut eocd = Vec::from(bytes.get(zip.eocd..).ok_or(Invalid)?);
    let offset = u32::try_from(start).map_err(|_| Invalid)?;
    eocd.get_mut(16..20)
        .ok_or(Invalid)?
        .copy_from_slice(&offset.to_le_bytes());
    let sections = [
        bytes.get(..start).ok_or(Invalid)?,
        bytes.get(zip.central..zip.eocd).ok_or(Invalid)?,
        &eocd,
    ];
    // Android's 1 MiB chunked digest uses the selected signature hash.
    // Start a new chunk at each of the three section boundaries.
    let count: usize = sections.iter().map(|s| s.len().div_ceil(CHUNK)).sum();
    let mut all = D::new();
    all.update([0x5a]);
    all.update(u32::try_from(count).map_err(|_| Invalid)?.to_le_bytes());
    for section in sections {
        for part in section.chunks(CHUNK) {
            let mut chunk = D::new();
            chunk.update([0xa5]);
            chunk.update((part.len() as u32).to_le_bytes());
            chunk.update(part);
            all.update(chunk.finalize());
        }
    }
    Ok(all.finalize())
}

#[cfg(test)]
mod tests;
