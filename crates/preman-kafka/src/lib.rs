//! Kafka for preman (record 124): connecting with preman-tls and SASL, the Java client's
//! partitioner, producing a record, and the codecs that turn a file's key and value into bytes.
//! Reads never join a consumer group.

pub mod avro;
pub mod client;
pub mod content;
pub mod partition;
pub mod produce;
pub mod protobuf;
pub mod registry;
pub mod topics;

pub use client::{ConnectOptions, Sasl, SaslMechanism, connect};
pub use produce::{Compression, OutgoingRecord, WrittenRecord, produce};
pub use topics::Topics;
