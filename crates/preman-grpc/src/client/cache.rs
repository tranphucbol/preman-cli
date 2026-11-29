//! Where a call finds an open connection. `invoke.ts` builds a new `grpc.Client` per call and
//! closes it after, which is [`FreshChannels`]; [`SharedChannels`] keeps one HTTP/2 connection
//! per authority, TLS flag and certificate material.

use std::sync::Mutex;

use preman_tls::certs::TlsCertOptions;

use crate::client::transport::Sender;

/// Where a call finds an open connection, and leaves the one it opened.
pub trait ChannelCache: Send + Sync {
    fn checkout(&self, authority: &str, tls: bool, certs: &TlsCertOptions) -> Option<Sender>;
    fn checkin(&self, authority: &str, tls: bool, certs: &TlsCertOptions, sender: Sender);
}

/// A connection per call, closed when the call ends.
#[derive(Debug, Default, Clone, Copy)]
pub struct FreshChannels;

impl ChannelCache for FreshChannels {
    fn checkout(&self, _: &str, _: bool, _: &TlsCertOptions) -> Option<Sender> {
        None
    }
    fn checkin(&self, _: &str, _: bool, _: &TlsCertOptions, _: Sender) {}
}

type Key = (String, bool, TlsCertOptions);

/// One live connection per authority, TLS flag and certificate material.
#[derive(Default)]
pub struct SharedChannels(Mutex<Vec<(Key, Sender)>>);

impl ChannelCache for SharedChannels {
    fn checkout(&self, authority: &str, tls: bool, certs: &TlsCertOptions) -> Option<Sender> {
        let mut open = self.0.lock().ok()?;
        open.retain(|(_, sender)| !sender.is_closed());
        open.iter()
            .find(|((a, t, c), _)| a == authority && *t == tls && c == certs)
            .map(|(_, sender)| sender.clone())
    }

    fn checkin(&self, authority: &str, tls: bool, certs: &TlsCertOptions, sender: Sender) {
        if let Ok(mut open) = self.0.lock() {
            open.retain(|((a, t, c), _)| !(a == authority && *t == tls && c == certs));
            open.push(((authority.to_owned(), tls, certs.clone()), sender));
        }
    }
}
