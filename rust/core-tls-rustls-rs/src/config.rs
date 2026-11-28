//! `secureContextOptions` and `httpsRequestOptions` for a Rust transport: one rustls client config
//! built from resolved certificate material, so the HTTP and gRPC stacks cannot drift apart in what
//! they trust or present (ADR-011).
//!
//! The roots are `webpki-roots` (the Mozilla set Node also bundles) with `--ssl-extra-ca-certs`
//! appended, never replacing them. `-k` swaps in a verifier that accepts any chain but still checks
//! the handshake signatures. A verification failure is reported as Node reports it - its OpenSSL
//! code, message and hostname reason - so [`failure_hints`] and the transport's error text read
//! the same as today; the wording of anything else rustls rejects is its own (ADR-003).

use std::fmt;
use std::sync::Arc;

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{
    CryptoProvider, WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature,
};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, OtherError, RootCertStore,
    SignatureScheme,
};
use rustls_pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use x509_cert::der::Decode;

use core_tls_rs::port::KeyForm;

use crate::certs::TlsCertOptions;

const HOSTNAME_MISMATCH_CODE: &str = "ERR_TLS_CERT_ALTNAME_INVALID";
const HOSTNAME_MISMATCH_MESSAGE: &str = "Hostname/IP does not match certificate's altnames";
const SELF_SIGNED: (&str, &str) = ("DEPTH_ZERO_SELF_SIGNED_CERT", "self-signed certificate");
const SELF_SIGNED_IN_CHAIN: (&str, &str) = (
    "SELF_SIGNED_CERT_IN_CHAIN",
    "self-signed certificate in certificate chain",
);
const LEAF_UNVERIFIED: (&str, &str) = (
    "UNABLE_TO_VERIFY_LEAF_SIGNATURE",
    "unable to verify the first certificate",
);
const NO_LOCAL_ISSUER: (&str, &str) = (
    "UNABLE_TO_GET_ISSUER_CERT_LOCALLY",
    "unable to get local issuer certificate",
);
const EXPIRED: (&str, &str) = ("CERT_HAS_EXPIRED", "certificate has expired");
const NOT_YET_VALID: (&str, &str) = ("CERT_NOT_YET_VALID", "certificate is not yet valid");

/// A certificate verification failure as Node words it: `code`, `message` and, for a hostname
/// mismatch, the `reason` naming the host and the certificate's names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeTlsError {
    pub code: String,
    pub message: String,
    pub reason: Option<String>,
}

impl fmt::Display for NodeTlsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NodeTlsError {}

impl NodeTlsError {
    fn new((code, message): (&str, &str)) -> Self {
        Self {
            code: code.to_owned(),
            message: message.to_owned(),
            reason: None,
        }
    }

    /// The Node error behind a rustls error, when the verifier raised one.
    pub fn of(error: &rustls::Error) -> Option<&NodeTlsError> {
        match error {
            rustls::Error::InvalidCertificate(CertificateError::Other(other)) => {
                other.0.downcast_ref()
            }
            _ => None,
        }
    }

    /// `tlsFailureHints` for this failure.
    pub fn hints(&self) -> Vec<String> {
        core_tls_rs::port::failure_hints(Some(&self.code), &self.message, self.reason.as_deref())
    }
}

/// `tlsFailureHints` for a rustls handshake error: advice naming the flag that fixes it, or nothing
/// when it is not a certificate problem.
pub fn failure_hints(error: &rustls::Error) -> Vec<String> {
    NodeTlsError::of(error)
        .map(NodeTlsError::hints)
        .unwrap_or_default()
}

fn crypto() -> Arc<CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

/// Node's `reason` for a name the certificate does not cover. The names are listed the way
/// `subjectaltname` spells them.
fn mismatch_reason(expected: &ServerName<'_>, presented: &[String]) -> String {
    let names: Vec<String> = presented
        .iter()
        .map(|name| {
            if let Some(dns) = name
                .strip_prefix("DnsName(\"")
                .and_then(|n| n.strip_suffix("\")"))
            {
                format!("DNS:{dns}")
            } else if let Some(ip) = name
                .strip_prefix("IpAddress(")
                .and_then(|n| n.strip_suffix(')'))
            {
                format!("IP Address:{ip}")
            } else {
                name.clone()
            }
        })
        .collect();
    match expected {
        ServerName::IpAddress(ip) => {
            let ip = std::net::IpAddr::from(*ip);
            let ips: Vec<&str> = names
                .iter()
                .filter_map(|n| n.strip_prefix("IP Address:"))
                .collect();
            format!("IP: {ip} is not in the cert's list: {}", ips.join(", "))
        }
        other => format!(
            "Host: {}. is not in the cert's altnames: {}",
            other.to_str(),
            names.join(", ")
        ),
    }
}

fn is_self_signed(der: &[u8]) -> bool {
    x509_cert::Certificate::from_der(der)
        .is_ok_and(|c| c.tbs_certificate().issuer() == c.tbs_certificate().subject())
}

/// The error OpenSSL would have reported for a chain rustls could not verify.
fn node_error(
    error: rustls::Error,
    leaf: &[u8],
    intermediates: &[CertificateDer<'_>],
    name: &ServerName<'_>,
) -> rustls::Error {
    let node = match &error {
        rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer) => {
            NodeTlsError::new(if intermediates.is_empty() && is_self_signed(leaf) {
                SELF_SIGNED
            } else if intermediates.iter().any(|c| is_self_signed(c)) {
                SELF_SIGNED_IN_CHAIN
            } else if intermediates.is_empty() {
                LEAF_UNVERIFIED
            } else {
                NO_LOCAL_ISSUER
            })
        }
        rustls::Error::InvalidCertificate(
            CertificateError::Expired | CertificateError::ExpiredContext { .. },
        ) => NodeTlsError::new(EXPIRED),
        rustls::Error::InvalidCertificate(
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. },
        ) => NodeTlsError::new(NOT_YET_VALID),
        rustls::Error::InvalidCertificate(CertificateError::NotValidForNameContext {
            expected,
            presented,
        }) => {
            let reason = mismatch_reason(expected, presented);
            NodeTlsError {
                code: HOSTNAME_MISMATCH_CODE.to_owned(),
                message: format!("{HOSTNAME_MISMATCH_MESSAGE}: {reason}"),
                reason: Some(reason),
            }
        }
        rustls::Error::InvalidCertificate(CertificateError::NotValidForName) => {
            let reason = mismatch_reason(name, &[]);
            NodeTlsError {
                code: HOSTNAME_MISMATCH_CODE.to_owned(),
                message: format!("{HOSTNAME_MISMATCH_MESSAGE}: {reason}"),
                reason: Some(reason),
            }
        }
        _ => return error,
    };
    rustls::Error::InvalidCertificate(CertificateError::Other(OtherError(Arc::new(node))))
}

/// The default verifier, reporting its failures as Node does.
#[derive(Debug)]
struct NodeVerifier(Arc<WebPkiServerVerifier>);

impl ServerCertVerifier for NodeVerifier {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        self.0
            .verify_server_cert(end_entity, intermediates, server_name, ocsp_response, now)
            .map_err(|e| node_error(e, end_entity, intermediates, server_name))
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.0.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_verify_schemes()
    }
}

/// `rejectUnauthorized: false`: any chain and any name, but a handshake still has to be signed by
/// the key in the certificate it presented.
#[derive(Debug)]
struct Insecure(WebPkiSupportedAlgorithms);

impl ServerCertVerifier for Insecure {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.supported_schemes()
    }
}

/// The trust store: the public roots, plus the extra CAs appended rather than replacing them.
pub fn root_store(certs: &TlsCertOptions) -> RootCertStore {
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    // A certificate webpki cannot take as an anchor is skipped, as OpenSSL skips what it cannot add.
    let _ =
        roots.add_parsable_certificates(certs.extra_roots().into_iter().map(CertificateDer::from));
    roots
}

/// The client config for `certs`, offering `alpn` (empty for HTTP/1.1, `h2` for gRPC). Fails when
/// the material cannot be loaded, which `resolveTlsCerts` normally reports first.
pub fn client_config(certs: &TlsCertOptions, alpn: &[&[u8]]) -> Result<ClientConfig, String> {
    let provider = crypto();
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?;
    let builder = if certs.insecure {
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Insecure(
                provider.signature_verification_algorithms,
            )))
    } else {
        let webpki =
            WebPkiServerVerifier::builder_with_provider(Arc::new(root_store(certs)), provider)
                .build()
                .map_err(|e| e.to_string())?;
        builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NodeVerifier(webpki)))
    };
    let mut config = match certs.client_identity()? {
        None => builder.with_no_client_auth(),
        Some(identity) => {
            let chain = identity
                .chain
                .into_iter()
                .map(CertificateDer::from)
                .collect();
            let key = match identity.form {
                KeyForm::Pkcs8 => PrivateKeyDer::Pkcs8(identity.key.into()),
                KeyForm::Pkcs1 => PrivateKeyDer::Pkcs1(identity.key.into()),
                KeyForm::Sec1 => PrivateKeyDer::Sec1(identity.key.into()),
            };
            builder
                .with_client_auth_cert(chain, key)
                .map_err(|e| e.to_string())?
        }
    };
    config.alpn_protocols = alpn.iter().map(|p| p.to_vec()).collect();
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn given_a_dns_mismatch_when_worded_then_it_reads_like_node() {
        let name = ServerName::try_from("localhost").map(|n| n.to_owned());
        let reason = name
            .map(|n| mismatch_reason(&n, &["DnsName(\"other.test\")".to_owned()]))
            .ok();
        assert_eq!(
            reason.as_deref(),
            Some("Host: localhost. is not in the cert's altnames: DNS:other.test")
        );
    }

    #[test]
    fn given_an_ip_mismatch_when_worded_then_only_ip_names_are_listed() {
        let name = ServerName::try_from("127.0.0.1").map(|n| n.to_owned());
        let presented = [
            "DnsName(\"a.test\")".to_owned(),
            "IpAddress(10.0.0.1)".to_owned(),
        ];
        let reason = name.map(|n| mismatch_reason(&n, &presented)).ok();
        assert_eq!(
            reason.as_deref(),
            Some("IP: 127.0.0.1 is not in the cert's list: 10.0.0.1")
        );
    }

    #[test]
    fn given_a_node_error_when_hinted_then_the_flag_is_named() {
        let name = ServerName::IpAddress(std::net::Ipv4Addr::LOCALHOST.into());
        let error = node_error(
            rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer),
            &[],
            &[],
            &name,
        );
        assert_eq!(failure_hints(&error).len(), 1);
        assert_eq!(
            NodeTlsError::of(&error).map(|e| e.code.as_str()),
            Some(LEAF_UNVERIFIED.0)
        );
    }

    #[test]
    fn given_no_material_when_configured_then_no_alpn_and_no_client_auth() {
        let config = client_config(&TlsCertOptions::default(), &[]);
        assert!(
            config.is_ok_and(
                |c| c.alpn_protocols.is_empty() && !c.client_auth_cert_resolver.has_certs()
            )
        );
    }
}
