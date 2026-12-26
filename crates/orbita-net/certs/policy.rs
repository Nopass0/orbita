//! Browser trust policy shared by the system and SDK transports. Certificate
//! validation, host names and signature checks always go through Rustls/WebPKI.
//! See docs/native-certificates.md for sources, dates and offline checks.
extern crate alloc;
use self::alloc::{sync::Arc, vec::Vec};
use rustls::{
    CertificateError, DigitallySignedStruct, Error, RootCertStore, SignatureScheme,
    client::{
        WebPkiServerVerifier,
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    },
    crypto::CryptoProvider,
    pki_types::{CertificateDer, ServerName, UnixTime},
};

const ROOT: &[u8] = include_bytes!("ru-root.der");
const ISSUERS: [&[u8]; 2] = [
    include_bytes!("ru-sub-2024.der"),
    include_bytes!("ru-sub-2022.der"),
];

/// The issuer certificates below are deliberately *not* trust anchors.
pub(crate) fn roots() -> Result<RootCertStore, Error> {
    let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    roots.add(CertificateDer::from(ROOT))?;
    Ok(roots)
}

#[derive(Debug)]
struct Issuers(Arc<WebPkiServerVerifier>);

/// Supplement a missing issuer only after UnknownIssuer. Neither the
/// intermediates nor a server certificate can add to the configured roots.
pub(crate) fn verifier(
    roots: RootCertStore,
    provider: Arc<CryptoProvider>,
) -> Result<Arc<dyn ServerCertVerifier>, rustls::client::VerifierBuilderError> {
    let webpki = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider).build()?;
    Ok(Arc::new(Issuers(webpki)))
}

impl ServerCertVerifier for Issuers {
    fn verify_server_cert(
        &self,
        leaf: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        match self.0.verify_server_cert(leaf, chain, name, ocsp, now) {
            Err(Error::InvalidCertificate(CertificateError::UnknownIssuer)) if chain.is_empty() => {
                let issuers = ISSUERS.map(CertificateDer::from);
                self.0.verify_server_cert(leaf, &issuers, name, ocsp, now)
            }
            result => result,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.0.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        self.0.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::time::Duration;
    const CBR: &[u8] = include_bytes!("tests/cbr-2022.der");
    const YANDEX: &[u8] = include_bytes!("tests/yandex-2026.der");
    const HOST: &str = "rt-nuc.sec.yandex.net";

    fn verify(
        trust: RootCertStore,
        leaf: &'static [u8],
        issuers: &[&'static [u8]],
        host: &'static str,
        time: u64,
    ) -> Result<ServerCertVerified, Error> {
        let provider = Arc::new(rustls_rustcrypto::provider());
        let chain: Vec<_> = issuers
            .iter()
            .map(|&der| CertificateDer::from(der))
            .collect();
        verifier(trust, provider).unwrap().verify_server_cert(
            &CertificateDer::from(leaf),
            &chain,
            &ServerName::try_from(host).unwrap(),
            &[],
            UnixTime::since_unix_epoch(Duration::from_secs(time)),
        )
    }

    #[test]
    fn russian_issuer_rollover_and_missing_intermediate_use_one_public_root() {
        assert_eq!(
            roots().unwrap().len(),
            webpki_roots::TLS_SERVER_ROOTS.len() + 1
        );
        for (leaf, ca, host, time) in [
            (CBR, ISSUERS[1], "www.cbr.ru", 1_672_444_800),
            (YANDEX, ISSUERS[0], HOST, 1_793_491_200),
        ] {
            for chain in [&[][..], &[ca][..]] {
                verify(roots().unwrap(), leaf, chain, host, time).unwrap();
                let public =
                    RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
                assert!(verify(public, leaf, chain, host, time).is_err());
            }
        }
    }

    #[test]
    fn untrusted_name_date_or_invalid_signature_must_fail() {
        for (leaf, host, time) in [
            (CBR, "www.cbr.ru", 1_793_491_200),
            (YANDEX, HOST, 1_672_444_800),
            (YANDEX, "other.example", 1_793_491_200),
        ] {
            assert!(matches!(
                verify(roots().unwrap(), leaf, &[], host, time),
                Err(Error::InvalidCertificate(_))
            ));
        }
        let verifier = verifier(roots().unwrap(), Arc::new(rustls_rustcrypto::provider())).unwrap();
        let mut invalid = YANDEX.to_vec();
        *invalid.last_mut().unwrap() ^= 1;
        assert!(
            verifier
                .verify_server_cert(
                    &CertificateDer::from(invalid),
                    &[],
                    &ServerName::try_from(HOST).unwrap(),
                    &[],
                    UnixTime::since_unix_epoch(Duration::from_secs(1_793_491_200))
                )
                .is_err()
        );
    }
}
