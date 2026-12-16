//! The broker: a framed request loop over the kafka-protocol crate's message types.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use bytes::{Buf, Bytes, BytesMut};
use kafka_protocol::messages::api_versions_response::ApiVersion;
use kafka_protocol::messages::metadata_response::{
    MetadataResponseBroker, MetadataResponsePartition, MetadataResponseTopic,
};
use kafka_protocol::messages::produce_response::{PartitionProduceResponse, TopicProduceResponse};
use kafka_protocol::messages::{
    ApiKey, ApiVersionsResponse, BrokerId, MetadataResponse, ProduceRequest, ProduceResponse,
    RequestHeader, RequestKind, ResponseHeader, ResponseKind, SaslAuthenticateRequest,
    SaslAuthenticateResponse, SaslHandshakeRequest, SaslHandshakeResponse, TopicName,
};
use kafka_protocol::protocol::{Decodable, Encodable, StrBytes};
use kafka_protocol::records::RecordBatchDecoder;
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
const SUPPORTED: [(ApiKey, i16, i16); 5] = [
    (ApiKey::Produce, 3, 7),
    (ApiKey::Metadata, 1, 4),
    (ApiKey::ApiVersions, 0, 3),
    (ApiKey::SaslHandshake, 1, 1),
    (ApiKey::SaslAuthenticate, 0, 2),
];
const FRAME_LENGTH: usize = 4;
const HEADER_PREFIX: usize = 4;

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
}

impl State {
    pub(crate) fn new(options: &FakeBrokerOptions, address: SocketAddr) -> Self {
        Self {
            address,
            partitions: options.topics.iter().cloned().collect(),
            login: options.plain_login.clone(),
            logs: BTreeMap::new(),
        }
    }

    pub(crate) fn records(&self, topic: &str) -> Vec<StoredRecord> {
        self.logs.get(topic).cloned().unwrap_or_default()
    }

    fn next_offset(&self, topic: &str, partition: i32) -> i64 {
        self.logs
            .get(topic)
            .map(|records| {
                records
                    .iter()
                    .filter(|record| record.partition == partition)
                    .count()
            })
            .unwrap_or_default() as i64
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
        let Some(reply) = answer(Bytes::from(frame), &state, &mut session) else {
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
fn answer(mut frame: Bytes, state: &Mutex<State>, session: &mut Session) -> Option<Vec<u8>> {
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
            let state = state.lock().ok()?;
            ResponseKind::Metadata(metadata(&state, request.topics.as_deref()))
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
                    let known = state
                        .partitions
                        .get(&name)
                        .is_some_and(|count| (0..*count).contains(&data.index));
                    if !known {
                        return response.with_error_code(UNKNOWN_TOPIC_OR_PARTITION);
                    }
                    let mut records = data.records.unwrap_or_default();
                    let Ok(sets) = RecordBatchDecoder::decode_all(&mut records) else {
                        return response.with_error_code(CORRUPT_MESSAGE);
                    };
                    let base = state.next_offset(&name, data.index);
                    let log = state.logs.entry(name.clone()).or_default();
                    let records = sets.into_iter().flat_map(|set| set.records);
                    for (offset, record) in (base..).zip(records) {
                        log.push(StoredRecord {
                            partition: data.index,
                            offset,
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
                    }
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
