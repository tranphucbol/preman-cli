//! `TlsCertInput`, outside `port` so the workspace port holds it without the rustls glue.

/// Certificate material as the user spelled it: paths, a passphrase, newman's `-k` switch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TlsCertInput {
    pub extra_ca_certs: Option<String>,
    pub client_cert: Option<String>,
    pub client_key: Option<String>,
    pub client_passphrase: Option<String>,
    pub insecure: Option<bool>,
}
