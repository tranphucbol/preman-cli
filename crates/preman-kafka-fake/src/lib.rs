//! An in-process Kafka broker for tests (record 124): one node that answers the requests a
//! producer and a group-less reader send (ApiVersions, Metadata, Produce, Fetch, ListOffsets,
//! and a SASL PLAIN login) and keeps every record it is given in memory. A second listener plays
//! a Confluent schema registry.
//!
//! It is not Kafka. It has no replication, no compression and no groups, and of retention and
//! transactions only what a test asks for by hand; it exists so preman's Kafka tests run without
//! Docker and without a cluster.

mod broker;
mod registry;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use broker::State;
pub use broker::{Appended, StoredRecord};
pub use registry::FakeRegistry;
use tokio::sync::oneshot;

/// What the fake broker serves.
#[derive(Debug, Clone, Default)]
pub struct FakeBrokerOptions {
    /// Topic names and their partition counts.
    pub topics: Vec<(String, i32)>,
    /// When set, every connection must log in with SASL PLAIN as this user and password.
    pub plain_login: Option<(String, String)>,
    /// When set, the listener speaks TLS with this certificate chain and key (PEM).
    pub tls: Option<(Vec<u8>, Vec<u8>)>,
    /// The port to listen on; 0 picks a free one.
    pub port: u16,
}

/// A running fake broker. It stops when dropped.
pub struct FakeBroker {
    address: SocketAddr,
    state: Arc<Mutex<State>>,
    stop: Option<oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl FakeBroker {
    pub fn start(options: FakeBrokerOptions) -> std::io::Result<Self> {
        let listener = std::net::TcpListener::bind(("127.0.0.1", options.port))?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let acceptor = options
            .tls
            .as_ref()
            .map(|(cert, key)| broker::acceptor(cert, key))
            .transpose()?;
        let state = Arc::new(Mutex::new(State::new(&options, address)));
        let (stop, stopped) = oneshot::channel();
        let served = Arc::clone(&state);
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("the fake broker's runtime starts");
            runtime.block_on(async move {
                let listener = tokio::net::TcpListener::from_std(listener)
                    .expect("the fake broker's listener registers");
                tokio::select! {
                    () = broker::serve(listener, served, acceptor) => {}
                    _ = stopped => {}
                }
            });
        });
        Ok(Self {
            address,
            state,
            stop: Some(stop),
            thread: Some(thread),
        })
    }

    /// `127.0.0.1:<port>`, as a bootstrap server.
    pub fn address(&self) -> String {
        self.address.to_string()
    }

    /// Appends records to one partition without a producer, for a test that needs a full topic
    /// fast; returns the first offset they took.
    pub fn append(
        &self,
        topic: &str,
        partition: i32,
        records: impl IntoIterator<Item = Appended>,
    ) -> i64 {
        self.state
            .lock()
            .map(|mut state| state.append(topic, partition, records))
            .unwrap_or_default()
    }

    /// Appends records inside a transaction left open: the high watermark counts them, but a
    /// read-committed reader sees nothing from the first of them on, and ListOffsets' latest
    /// answers that offset, until [`Self::commit`]. Returns the first offset they took.
    pub fn append_in_transaction(
        &self,
        topic: &str,
        partition: i32,
        records: impl IntoIterator<Item = Appended>,
    ) -> i64 {
        self.state
            .lock()
            .map(|mut state| state.append_in_transaction(topic, partition, records))
            .unwrap_or_default()
    }

    /// Commits the partition's open transaction: its commit marker takes the next offset, and a
    /// reader never sees it. Returns the marker's offset.
    pub fn commit(&self, topic: &str, partition: i32) -> i64 {
        self.state
            .lock()
            .map(|mut state| state.commit(topic, partition))
            .unwrap_or_default()
    }

    /// As retention would: the next Fetch request first deletes the partition's records before
    /// `before`, so a reader that already chose an offset under it finds it gone.
    pub fn expire_on_next_fetch(&self, topic: &str, partition: i32, before: i64) {
        if let Ok(mut state) = self.state.lock() {
            state.expire_on_next_fetch(topic, partition, before);
        }
    }

    /// Gives `topic` this many partitions, as adding partitions to a live topic does.
    pub fn set_partitions(&self, topic: &str, count: i32) {
        if let Ok(mut state) = self.state.lock() {
            state.set_partitions(topic, count);
        }
    }

    /// Makes every Fetch request wait this long before the broker takes it, as a slow broker
    /// does; `fetches` counts a request once it is taken.
    pub fn delay_fetches(&self, delay: std::time::Duration) {
        if let Ok(mut state) = self.state.lock() {
            state.delay_fetches(delay);
        }
    }

    /// How many times a client asked for every topic's metadata.
    pub fn topic_listings(&self) -> usize {
        self.state
            .lock()
            .map(|state| state.listings())
            .unwrap_or_default()
    }

    /// How many Fetch requests the broker took.
    pub fn fetches(&self) -> usize {
        self.state
            .lock()
            .map(|state| state.fetches())
            .unwrap_or_default()
    }

    /// How many Fetch requests reached the broker, including those `delay_fetches` still holds.
    pub fn fetches_asked(&self) -> usize {
        self.state
            .lock()
            .map(|state| state.fetches_asked())
            .unwrap_or_default()
    }

    /// Every record written to `topic`, in the order they arrived.
    pub fn records(&self, topic: &str) -> Vec<StoredRecord> {
        self.state
            .lock()
            .map(|state| state.records(topic))
            .unwrap_or_default()
    }
}

impl Drop for FakeBroker {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
