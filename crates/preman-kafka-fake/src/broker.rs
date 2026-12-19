//! The broker: a framed request loop over the kafka-protocol crate's message types.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::{Buf, Bytes, BytesMut};
use kafka_protocol::messages::api_versions_response::ApiVersion;
use kafka_protocol::messages::fetch_response::{FetchableTopicResponse, PartitionData};
use kafka_protocol::messages::list_offsets_response::{
    ListOffsetsPartitionResponse, ListOffsetsTopicResponse,
};
use kafka_protocol::messages::metadata_response::{
    MetadataResponseBroker, MetadataResponsePartition, MetadataResponseTopic,
};
use kafka_protocol::messages::produce_response::{PartitionProduceResponse, TopicProduceResponse};
use kafka_protocol::messages::{
    ApiKey, ApiVersionsResponse, BrokerId, FetchRequest, FetchResponse, ListOffsetsRequest,
    ListOffsetsResponse, MetadataResponse, ProduceRequest, ProduceResponse, RequestHeader,
    RequestKind, ResponseHeader, ResponseKind, SaslAuthenticateRequest, SaslAuthenticateResponse,
    SaslHandshakeRequest, SaslHandshakeResponse, TopicName,
};
use kafka_protocol::protocol::{Decodable, Encodable, StrBytes};
use kafka_protocol::records::{
    Compression, Record, RecordBatchDecoder, RecordBatchEncoder, RecordEncodeOptions, TimestampType,
};
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

use crate::FakeBrokerOptions;

const NODE_ID: i32 = 0;
const NONE: i16 = 0;
const UNKNOWN_TOPIC_OR_PARTITION: i16 = 3;
const CORRUPT_MESSAGE: i16 = 2;
const UNSUPPORTED_SASL_MECHANISM: i16 = 33;
const ILLEGAL_SASL_STATE: i16 = 34;
const SASL_AUTHENTICATION_FAILED: i16 = 58;
const PLAIN: &str = "PLAIN";
const LOGIN_REFUSED: &str = "Authentication failed: Invalid username or password";
/// The versions this broker answers, per API key: what rskafka 0.6 asks for.
const SUPPORTED: [(ApiKey, i16, i16); 7] = [
    (ApiKey::Produce, 3, 7),
    (ApiKey::Fetch, 4, 4),
    (ApiKey::ListOffsets, 1, 3),
    (ApiKey::Metadata, 1, 4),
    (ApiKey::ApiVersions, 0, 3),
    (ApiKey::SaslHandshake, 1, 1),
    (ApiKey::SaslAuthenticate, 0, 2),
];
const OFFSET_OUT_OF_RANGE: i16 = 1;
/// The isolation level of a reader that sees only committed records.
const READ_COMMITTED: i8 = 1;
/// ListOffsets' sentinels for the log's first and next offset.
const EARLIEST_TIMESTAMP: i64 = -2;
const LATEST_TIMESTAMP: i64 = -1;
/// What ListOffsets answers for a timestamp no record reaches.
const NO_OFFSET: i64 = -1;
const RECORD_VERSION: i8 = 2;
/// How often a fetch with nothing to return looks again before its `max_wait_ms` is up.
const FETCH_POLL: Duration = Duration::from_millis(5);
const FRAME_LENGTH: usize = 4;
const HEADER_PREFIX: usize = 4;

/// A record to append without a producer: what a test seeds a partition with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Appended {
    pub key: Option<Vec<u8>>,
    pub value: Option<Vec<u8>>,
    pub headers: Vec<(String, Option<Vec<u8>>)>,
    pub timestamp: i64,
}

/// One record as the broker stored it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRecord {
    pub partition: i32,
    pub offset: i64,
    pub key: Option<Vec<u8>>,
    pub value: Option<Vec<u8>>,
    pub headers: Vec<(String, Option<Vec<u8>>)>,
    pub timestamp: i64,
}

pub(crate) struct State {
    address: SocketAddr,
    partitions: BTreeMap<String, i32>,
    login: Option<(String, String)>,
    logs: BTreeMap<String, Vec<StoredRecord>>,
    by_partition: BTreeMap<(String, i32), PartitionLog>,
    /// Metadata requests that asked for every topic: what a topic listing costs.
    listings: usize,
    /// Fetch requests answered: a reader that fetched has chosen its offsets.
    fetches: usize,
    /// Fetch requests that reached the broker, counted before `fetch_delay` holds them.
    fetches_asked: usize,
    /// How long a Fetch request waits before the broker takes it, as a slow broker or a slow
    /// first connection would.
    fetch_delay: Duration,
}

/// One partition's offsets, from 0.
#[derive(Debug, Default)]
struct PartitionLog {
    entries: Vec<Entry>,
    /// The first offset retention kept.
    start: i64,
    /// The first offset of a transaction not yet committed: a read-committed reader sees nothing
    /// from here on, while the high watermark already counts it.
    open_from: Option<i64>,
    /// Retention that takes effect when the next Fetch arrives, so a test can move it past an
    /// offset a reader has already chosen.
    start_on_fetch: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    /// A record, as an index into its topic's log.
    Record(usize),
    /// A transaction's commit marker: it takes an offset, and a reader never sees it.
    Marker,
}

impl PartitionLog {
    fn next_offset(&self) -> i64 {
        i64::try_from(self.entries.len()).unwrap_or(i64::MAX)
    }

    /// The last stable offset: the end a read-committed reader sees.
    fn stable_offset(&self) -> i64 {
        self.open_from.unwrap_or_else(|| self.next_offset())
    }

    /// Where a reader at `isolation_level` stops.
    fn visible_end(&self, isolation_level: i8) -> i64 {
        if isolation_level == READ_COMMITTED {
            self.stable_offset()
        } else {
            self.next_offset()
        }
    }
}

impl State {
    pub(crate) fn new(options: &FakeBrokerOptions, address: SocketAddr) -> Self {
        Self {
            address,
            partitions: options.topics.iter().cloned().collect(),
            login: options.plain_login.clone(),
            logs: BTreeMap::new(),
            by_partition: BTreeMap::new(),
            listings: 0,
            fetches: 0,
            fetches_asked: 0,
            fetch_delay: Duration::ZERO,
        }
    }

    pub(crate) fn listings(&self) -> usize {
        self.listings
    }

    pub(crate) fn fetches(&self) -> usize {
        self.fetches
    }

    pub(crate) fn fetches_asked(&self) -> usize {
        self.fetches_asked
    }

    pub(crate) fn delay_fetches(&mut self, delay: Duration) {
        self.fetch_delay = delay;
    }

    /// Appends records to one partition as if a producer had written them; returns the first
    /// offset given.
    pub(crate) fn append(
        &mut self,
        topic: &str,
        partition: i32,
        records: impl IntoIterator<Item = Appended>,
    ) -> i64 {
        let log = self.logs.entry(topic.to_owned()).or_default();
        let partition_log = self
            .by_partition
            .entry((topic.to_owned(), partition))
            .or_default();
        let base = partition_log.next_offset();
        for (offset, record) in (base..).zip(records) {
            partition_log.entries.push(Entry::Record(log.len()));
            log.push(StoredRecord {
                partition,
                offset,
                key: record.key,
                value: record.value,
                headers: record.headers,
                timestamp: record.timestamp,
            });
        }
        base
    }

    /// Appends records inside a transaction that stays open until [`Self::commit`]; returns the
    /// first offset given.
    pub(crate) fn append_in_transaction(
        &mut self,
        topic: &str,
        partition: i32,
        records: impl IntoIterator<Item = Appended>,
    ) -> i64 {
        let base = self.append(topic, partition, records);
        let partition_log = self.partition_log_mut(topic, partition);
        partition_log.open_from.get_or_insert(base);
        base
    }

    /// Commits the partition's open transaction with a marker; returns the marker's offset.
    pub(crate) fn commit(&mut self, topic: &str, partition: i32) -> i64 {
        let partition_log = self.partition_log_mut(topic, partition);
        let marker = partition_log.next_offset();
        partition_log.entries.push(Entry::Marker);
        partition_log.open_from = None;
        marker
    }

    pub(crate) fn expire_on_next_fetch(&mut self, topic: &str, partition: i32, before: i64) {
        self.partition_log_mut(topic, partition).start_on_fetch = Some(before);
    }

    pub(crate) fn set_partitions(&mut self, topic: &str, count: i32) {
        self.partitions.insert(topic.to_owned(), count);
    }

    fn partition_log_mut(&mut self, topic: &str, partition: i32) -> &mut PartitionLog {
        self.by_partition
            .entry((topic.to_owned(), partition))
            .or_default()
    }

    fn partition_log(&self, topic: &str, partition: i32) -> Option<&PartitionLog> {
        self.by_partition.get(&(topic.to_owned(), partition))
    }

    fn apply_retention(&mut self) {
        for partition_log in self.by_partition.values_mut() {
            if let Some(start) = partition_log.start_on_fetch.take() {
                partition_log.start = partition_log.start.max(start);
            }
        }
    }

    /// The records a reader sees from `from` up to, not including, `end`, in offset order.
    fn visible_records(
        &self,
        topic: &str,
        partition: i32,
        from: i64,
        end: i64,
    ) -> impl Iterator<Item = &StoredRecord> {
        let log = self.logs.get(topic);
        let partition_log = self.partition_log(topic, partition);
        let start = partition_log.map_or(0, |partition_log| partition_log.start);
        let first = usize::try_from(from.max(start)).unwrap_or(0);
        let last = usize::try_from(end).unwrap_or(0);
        partition_log
            .into_iter()
            .flat_map(move |partition_log| {
                partition_log
                    .entries
                    .get(first..last.max(first).min(partition_log.entries.len()))
                    .unwrap_or_default()
            })
            .filter_map(move |entry| match entry {
                Entry::Record(index) => log.and_then(|log| log.get(*index)),
                Entry::Marker => None,
            })
    }

    fn knows(&self, topic: &str, partition: i32) -> bool {
        self.partitions
            .get(topic)
            .is_some_and(|count| (0..*count).contains(&partition))
    }

    pub(crate) fn records(&self, topic: &str) -> Vec<StoredRecord> {
        self.logs.get(topic).cloned().unwrap_or_default()
    }
}

pub(crate) fn acceptor(cert: &[u8], key: &[u8]) -> std::io::Result<TlsAcceptor> {
    let invalid = |error: String| std::io::Error::new(std::io::ErrorKind::InvalidInput, error);
    let certs = CertificateDer::pem_slice_iter(cert)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| invalid(error.to_string()))?;
    let key = PrivateKeyDer::from_pem_slice(key).map_err(|error| invalid(error.to_string()))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| invalid(error.to_string()))?
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

pub(crate) async fn serve(
    listener: TcpListener,
    state: Arc<Mutex<State>>,
    acceptor: Option<TlsAcceptor>,
) {
    while let Ok((socket, _)) = listener.accept().await {
        let state = Arc::clone(&state);
        let acceptor = acceptor.clone();
        tokio::spawn(async move {
            match acceptor {
                Some(acceptor) => {
                    if let Ok(stream) = acceptor.accept(socket).await {
                        connection(stream, state).await;
                    }
                }
                None => connection(socket, state).await,
            }
        });
    }
}

async fn connection<S: AsyncRead + AsyncWrite + Unpin>(mut stream: S, state: Arc<Mutex<State>>) {
    let needs_login = state
        .lock()
        .map(|state| state.login.is_some())
        .unwrap_or(false);
    let mut session = Session {
        logged_in: !needs_login,
        handshaken: false,
    };
    loop {
        let mut length = [0_u8; FRAME_LENGTH];
        if stream.read_exact(&mut length).await.is_err() {
            return;
        }
        let mut frame = vec![0_u8; u32::from_be_bytes(length) as usize];
        if stream.read_exact(&mut frame).await.is_err() {
            return;
        }
        let Some(reply) = answer(Bytes::from(frame), &state, &mut session).await else {
            return;
        };
        let mut out = Vec::with_capacity(FRAME_LENGTH + reply.len());
        out.extend_from_slice(&(reply.len() as u32).to_be_bytes());
        out.extend_from_slice(&reply);
        if stream.write_all(&out).await.is_err() {
            return;
        }
    }
}

struct Session {
    logged_in: bool,
    handshaken: bool,
}

/// The encoded response to one request frame; `None` closes the connection.
async fn answer(mut frame: Bytes, state: &Mutex<State>, session: &mut Session) -> Option<Vec<u8>> {
    if frame.len() < HEADER_PREFIX {
        return None;
    }
    let api_key = ApiKey::try_from(i16::from_be_bytes([frame[0], frame[1]])).ok()?;
    let version = i16::from_be_bytes([frame[2], frame[3]]);
    let header = RequestHeader::decode(&mut frame, api_key.request_header_version(version)).ok()?;
    let request = RequestKind::decode(api_key, &mut frame, version).ok()?;
    let allowed_before_login = matches!(
        api_key,
        ApiKey::ApiVersions | ApiKey::SaslHandshake | ApiKey::SaslAuthenticate
    );
    if !session.logged_in && !allowed_before_login {
        return None;
    }
    let response = match request {
        RequestKind::ApiVersions(_) => ResponseKind::ApiVersions(api_versions()),
        RequestKind::Metadata(request) => {
            let mut state = state.lock().ok()?;
            if request.topics.is_none() {
                state.listings += 1;
            }
            ResponseKind::Metadata(metadata(&state, request.topics.as_deref()))
        }
        RequestKind::Fetch(request) => {
            let delay = {
                let mut state = state.lock().ok()?;
                state.fetches_asked += 1;
                state.fetch_delay
            };
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            {
                let mut state = state.lock().ok()?;
                state.fetches += 1;
                state.apply_retention();
            }
            ResponseKind::Fetch(fetch(state, &request).await?)
        }
        RequestKind::ListOffsets(request) => {
            let state = state.lock().ok()?;
            ResponseKind::ListOffsets(list_offsets(&state, &request))
        }
        RequestKind::Produce(request) => {
            let mut state = state.lock().ok()?;
            ResponseKind::Produce(produce(&mut state, request))
        }
        RequestKind::SaslHandshake(request) => {
            ResponseKind::SaslHandshake(handshake(&request, session))
        }
        RequestKind::SaslAuthenticate(request) => {
            let state = state.lock().ok()?;
            ResponseKind::SaslAuthenticate(authenticate(&state, &request, session))
        }
        _ => return None,
    };
    let mut out = BytesMut::new();
    ResponseHeader::default()
        .with_correlation_id(header.correlation_id)
        .encode(&mut out, api_key.response_header_version(version))
        .ok()?;
    response.encode(&mut out, version).ok()?;
    Some(out.to_vec())
}

fn api_versions() -> ApiVersionsResponse {
    ApiVersionsResponse::default().with_api_keys(
        SUPPORTED
            .iter()
            .map(|(key, min, max)| {
                ApiVersion::default()
                    .with_api_key(*key as i16)
                    .with_min_version(*min)
                    .with_max_version(*max)
            })
            .collect(),
    )
}

fn metadata(
    state: &State,
    requested: Option<&[kafka_protocol::messages::metadata_request::MetadataRequestTopic]>,
) -> MetadataResponse {
    let names: Vec<String> = match requested {
        Some(topics) => topics
            .iter()
            .filter_map(|topic| topic.name.as_ref().map(|name| name.0.as_str().to_owned()))
            .collect(),
        None => state.partitions.keys().cloned().collect(),
    };
    let topics = names
        .into_iter()
        .map(|name| {
            let topic = MetadataResponseTopic::default()
                .with_name(Some(TopicName(StrBytes::from_string(name.clone()))));
            match state.partitions.get(&name) {
                Some(count) => topic.with_partitions(
                    (0..*count)
                        .map(|index| {
                            MetadataResponsePartition::default()
                                .with_partition_index(index)
                                .with_leader_id(BrokerId(NODE_ID))
                                .with_replica_nodes(vec![BrokerId(NODE_ID)])
                                .with_isr_nodes(vec![BrokerId(NODE_ID)])
                        })
                        .collect(),
                ),
                None => topic.with_error_code(UNKNOWN_TOPIC_OR_PARTITION),
            }
        })
        .collect();
    MetadataResponse::default()
        .with_brokers(vec![
            MetadataResponseBroker::default()
                .with_node_id(BrokerId(NODE_ID))
                .with_host(StrBytes::from_string(state.address.ip().to_string()))
                .with_port(i32::from(state.address.port())),
        ])
        .with_controller_id(BrokerId(NODE_ID))
        .with_topics(topics)
}

fn produce(state: &mut State, request: ProduceRequest) -> ProduceResponse {
    let responses = request
        .topic_data
        .into_iter()
        .map(|topic| {
            let name = topic.name.0.as_str().to_owned();
            let partitions = topic
                .partition_data
                .into_iter()
                .map(|data| {
                    let response = PartitionProduceResponse::default().with_index(data.index);
                    if !state.knows(&name, data.index) {
                        return response.with_error_code(UNKNOWN_TOPIC_OR_PARTITION);
                    }
                    let mut records = data.records.unwrap_or_default();
                    let Ok(sets) = RecordBatchDecoder::decode_all(&mut records) else {
                        return response.with_error_code(CORRUPT_MESSAGE);
                    };
                    let records =
                        sets.into_iter()
                            .flat_map(|set| set.records)
                            .map(|record| Appended {
                                key: record.key.map(|key| key.to_vec()),
                                value: record.value.map(|value| value.to_vec()),
                                headers: record
                                    .headers
                                    .into_iter()
                                    .map(|(key, value)| {
                                        (key.as_str().to_owned(), value.map(|value| value.to_vec()))
                                    })
                                    .collect(),
                                timestamp: record.timestamp,
                            });
                    let base = state.append(&name, data.index, records);
                    response.with_error_code(NONE).with_base_offset(base)
                })
                .collect();
            TopicProduceResponse::default()
                .with_name(topic.name)
                .with_partition_responses(partitions)
        })
        .collect();
    ProduceResponse::default().with_responses(responses)
}

/// Answers at once when any partition has records past its offset, otherwise looks again until
/// `max_wait_ms` is up, as a broker holds an empty fetch open.
async fn fetch(state: &Mutex<State>, request: &FetchRequest) -> Option<FetchResponse> {
    let deadline =
        Instant::now() + Duration::from_millis(u64::try_from(request.max_wait_ms).unwrap_or(0));
    loop {
        let (response, found) = {
            let state = state.lock().ok()?;
            fetch_now(&state, request)
        };
        if found || Instant::now() >= deadline {
            return Some(response);
        }
        tokio::time::sleep(FETCH_POLL).await;
    }
}

fn fetch_now(state: &State, request: &FetchRequest) -> (FetchResponse, bool) {
    let mut found = false;
    let mut budget = usize::try_from(request.max_bytes).unwrap_or(0);
    let responses = request
        .topics
        .iter()
        .map(|topic| {
            let name = topic.topic.0.as_str();
            let partitions = topic
                .partitions
                .iter()
                .map(|wanted| {
                    let response = PartitionData::default().with_partition_index(wanted.partition);
                    if !state.knows(name, wanted.partition) {
                        return response.with_error_code(UNKNOWN_TOPIC_OR_PARTITION);
                    }
                    let partition_log = state.partition_log(name, wanted.partition);
                    let end = partition_log.map_or(0, PartitionLog::next_offset);
                    let stable = partition_log.map_or(0, PartitionLog::stable_offset);
                    let start = partition_log.map_or(0, |partition_log| partition_log.start);
                    let visible_end = partition_log.map_or(0, |partition_log| {
                        partition_log.visible_end(request.isolation_level)
                    });
                    let response = response
                        .with_high_watermark(end)
                        .with_last_stable_offset(stable)
                        .with_log_start_offset(start);
                    if wanted.fetch_offset < start || wanted.fetch_offset > end {
                        return response.with_error_code(OFFSET_OUT_OF_RANGE);
                    }
                    let limit = usize::try_from(wanted.partition_max_bytes)
                        .unwrap_or(0)
                        .min(budget);
                    let (records, size) = batch(
                        state.visible_records(
                            name,
                            wanted.partition,
                            wanted.fetch_offset,
                            visible_end,
                        ),
                        limit,
                    );
                    budget = budget.saturating_sub(size);
                    found |= !records.is_empty();
                    let mut encoded = BytesMut::new();
                    if !records.is_empty()
                        && RecordBatchEncoder::encode(
                            &mut encoded,
                            &records,
                            &RecordEncodeOptions {
                                version: RECORD_VERSION,
                                compression: Compression::None,
                            },
                        )
                        .is_err()
                    {
                        return response.with_error_code(CORRUPT_MESSAGE);
                    }
                    response
                        .with_error_code(NONE)
                        .with_records(Some(encoded.freeze()))
                })
                .collect();
            FetchableTopicResponse::default()
                .with_topic(topic.topic.clone())
                .with_partitions(partitions)
        })
        .collect();
    (FetchResponse::default().with_responses(responses), found)
}

/// The records from the front of `stored` that fit in `limit` bytes, and at least one, as a
/// broker returns a first record bigger than the limit rather than nothing.
fn batch<'a>(stored: impl Iterator<Item = &'a StoredRecord>, limit: usize) -> (Vec<Record>, usize) {
    let mut records = Vec::new();
    let mut size = 0;
    for record in stored {
        let length = record.key.as_ref().map_or(0, Vec::len)
            + record.value.as_ref().map_or(0, Vec::len)
            + record
                .headers
                .iter()
                .map(|(key, value)| key.len() + value.as_ref().map_or(0, Vec::len))
                .sum::<usize>();
        if !records.is_empty() && size + length > limit {
            break;
        }
        size += length;
        records.push(Record {
            transactional: false,
            control: false,
            delete_horizon: false,
            partition_leader_epoch: 0,
            producer_id: -1,
            producer_epoch: -1,
            timestamp_type: TimestampType::Creation,
            offset: record.offset,
            sequence: -1,
            timestamp: record.timestamp,
            key: record.key.clone().map(Bytes::from),
            value: record.value.clone().map(Bytes::from),
            headers: record
                .headers
                .iter()
                .map(|(key, value)| {
                    (
                        StrBytes::from_string(key.clone()),
                        value.clone().map(Bytes::from),
                    )
                })
                .collect(),
        });
        if size >= limit {
            break;
        }
    }
    (records, size)
}

fn list_offsets(state: &State, request: &ListOffsetsRequest) -> ListOffsetsResponse {
    let topics = request
        .topics
        .iter()
        .map(|topic| {
            let name = topic.name.0.as_str();
            let partitions = topic
                .partitions
                .iter()
                .map(|wanted| {
                    let response = ListOffsetsPartitionResponse::default()
                        .with_partition_index(wanted.partition_index);
                    if !state.knows(name, wanted.partition_index) {
                        return response.with_error_code(UNKNOWN_TOPIC_OR_PARTITION);
                    }
                    let partition_log = state.partition_log(name, wanted.partition_index);
                    let visible_end = partition_log.map_or(0, |partition_log| {
                        partition_log.visible_end(request.isolation_level)
                    });
                    let (offset, timestamp) = match wanted.timestamp {
                        EARLIEST_TIMESTAMP => (
                            partition_log.map_or(0, |partition_log| partition_log.start),
                            NO_OFFSET,
                        ),
                        LATEST_TIMESTAMP => (visible_end, NO_OFFSET),
                        at => state
                            .visible_records(name, wanted.partition_index, 0, visible_end)
                            .find(|record| record.timestamp >= at)
                            .map_or((NO_OFFSET, NO_OFFSET), |record| {
                                (record.offset, record.timestamp)
                            }),
                    };
                    response
                        .with_error_code(NONE)
                        .with_offset(offset)
                        .with_timestamp(timestamp)
                })
                .collect();
            ListOffsetsTopicResponse::default()
                .with_name(topic.name.clone())
                .with_partitions(partitions)
        })
        .collect();
    ListOffsetsResponse::default().with_topics(topics)
}

fn handshake(request: &SaslHandshakeRequest, session: &mut Session) -> SaslHandshakeResponse {
    let response =
        SaslHandshakeResponse::default().with_mechanisms(vec![StrBytes::from_static_str(PLAIN)]);
    if request.mechanism.as_str() == PLAIN {
        session.handshaken = true;
        response.with_error_code(NONE)
    } else {
        response.with_error_code(UNSUPPORTED_SASL_MECHANISM)
    }
}

fn authenticate(
    state: &State,
    request: &SaslAuthenticateRequest,
    session: &mut Session,
) -> SaslAuthenticateResponse {
    if !session.handshaken {
        return SaslAuthenticateResponse::default().with_error_code(ILLEGAL_SASL_STATE);
    }
    // PLAIN is `authzid NUL user NUL password`.
    let mut parts = request.auth_bytes.chunk().split(|byte| *byte == 0).skip(1);
    let user = parts.next().map(String::from_utf8_lossy);
    let password = parts.next().map(String::from_utf8_lossy);
    let accepted = match (&state.login, user, password) {
        (Some((expected_user, expected_password)), Some(user), Some(password)) => {
            *expected_user == user && *expected_password == password
        }
        (None, ..) => true,
        _ => false,
    };
    if accepted {
        session.logged_in = true;
        SaslAuthenticateResponse::default().with_error_code(NONE)
    } else {
        SaslAuthenticateResponse::default()
            .with_error_code(SASL_AUTHENTICATION_FAILED)
            .with_error_message(Some(StrBytes::from_static_str(LOGIN_REFUSED)))
    }
}
