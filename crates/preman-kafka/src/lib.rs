//! Kafka for preman (record 124): connecting with preman-tls and SASL, the Java client's
//! partitioner, producing a record, reading topics in bounded memory, and the codecs that turn a
//! key and value into bytes and back.
//! Reads never join a consumer group.

pub mod avro;
pub mod client;
pub mod consume;
pub mod content;
pub mod decode;
pub mod partition;
pub mod produce;
pub mod protobuf;
pub mod registry;
pub mod ring;
pub mod spill;
pub mod topics;

pub use client::{ConnectOptions, Sasl, SaslMechanism, connect, timed_out};
pub use produce::{Compression, OutgoingRecord, WrittenRecord, produce};
pub use topics::{Topics, list_all};
