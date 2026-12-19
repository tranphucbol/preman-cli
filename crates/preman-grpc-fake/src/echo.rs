//! `test.echo.EchoService`: `Echo` and `Ping` echo the request, or fail as its `mode` asks, as the
//! TypeScript's e2e test handler did.

use std::convert::Infallible;
use std::sync::Arc;
use std::task::{Context, Poll};

use preman_protobuf::{Method, Schema};
use serde_json::json;
use tonic::codegen::{BoxFuture, Service, http};
use tonic::server::{NamedService, UnaryService};

use crate::Shared;
use crate::codec::Raw;

const SERVICE: &str = "test.echo.EchoService";
const METHODS: [&str; 2] = ["Echo", "Ping"];
const HANDLED_BY: (&str, &str) = ("x-handled-by", "test-server");

/// One unary method's handler.
#[derive(Clone)]
struct Echo {
    method: Arc<Method>,
}

impl UnaryService<Vec<u8>> for Echo {
    type Response = Vec<u8>;
    type Future = BoxFuture<tonic::Response<Vec<u8>>, tonic::Status>;

    fn call(&mut self, request: tonic::Request<Vec<u8>>) -> Self::Future {
        let method = Arc::clone(&self.method);
        Box::pin(async move {
            let body = preman_protobuf::deserialize(&method.input, request.get_ref(), true)
                .map_err(tonic::Status::internal)?;
            match body["mode"].as_str() {
                Some("TRANSPORT_FAIL") => {
                    let mut trailers = tonic::metadata::MetadataMap::new();
                    trailers.insert(
                        HANDLED_BY.0,
                        tonic::metadata::MetadataValue::from_static(HANDLED_BY.1),
                    );
                    Err(tonic::Status::with_metadata(
                        tonic::Code::Internal,
                        "handler exploded",
                        trailers,
                    ))
                }
                mode => {
                    let return_code = if mode == Some("BUSINESS_FAIL") {
                        "INVALID_ARGUMENT"
                    } else {
                        "OK"
                    };
                    let reply = json!({
                        "return_code": return_code,
                        "message": "pong",
                        "echoed": body["text"],
                        "amount": body["amount"],
                        "trans_id": body["trans_id"],
                    });
                    let bytes = preman_protobuf::serialize(&method.output, &reply, true)
                        .map_err(tonic::Status::internal)?;
                    Ok(tonic::Response::new(bytes))
                }
            }
        })
    }
}

#[derive(Clone)]
pub(crate) struct EchoServer {
    methods: Vec<(String, Arc<Method>)>,
    shared: Arc<Shared>,
}

impl EchoServer {
    pub(crate) fn new(schema: &Schema, shared: Arc<Shared>) -> std::io::Result<Self> {
        let missing = || std::io::Error::other(format!("{SERVICE} is not in the fixture"));
        let service = schema.service(SERVICE).ok_or_else(missing)?;
        let methods = METHODS
            .iter()
            .map(|name| {
                let method = schema.method(&service, name).ok_or_else(missing)?;
                Ok((method.path.clone(), Arc::new(method)))
            })
            .collect::<std::io::Result<_>>()?;
        Ok(Self { methods, shared })
    }
}

impl NamedService for EchoServer {
    const NAME: &'static str = SERVICE;
}

impl Service<http::Request<tonic::body::Body>> for EchoServer {
    type Response = http::Response<tonic::body::Body>;
    type Error = Infallible;
    type Future = BoxFuture<Self::Response, Infallible>;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: http::Request<tonic::body::Body>) -> Self::Future {
        self.shared.record(&request);
        let method = self
            .methods
            .iter()
            .find(|(path, _)| path == request.uri().path())
            .map(|(_, method)| Arc::clone(method));
        Box::pin(async move {
            Ok(match method {
                Some(method) => {
                    tonic::server::Grpc::new(Raw)
                        .unary(Echo { method }, request)
                        .await
                }
                None => tonic::Status::unimplemented("").into_http(),
            })
        })
    }
}
