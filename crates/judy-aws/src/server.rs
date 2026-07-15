//! HTTP/1.1 listener lifecycle and request/outcome orchestration.
//!
//! The server owns transport sequencing but not provider semantics. For every
//! request it parses a bounded operation, awaits the backend, records the final
//! backend/wire outcome, and only then renders a response or deliberately drops
//! the connection. This ordering is critical for post-commit response-loss
//! evidence: the backend must commit before returning `DropConnection`, and the
//! ledger record must exist before Hyper observes the handler error.

use std::{
    net::SocketAddr,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use http::{Request, Response};
use http_body_util::Full;
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use thiserror::Error;
use tokio::{
    net::TcpListener,
    sync::watch,
    task::{JoinHandle, JoinSet},
};

use crate::{
    AwsRequestContext, DurableS3Backend, LedgerOutcome, RequestLedger, RequestRecord, S3Backend,
    request::parse_request,
    response::render_error,
    server_outcome::{
        DropConnection, RequestEvidence, handle_durable_outcome, handle_protocol_outcome,
    },
};

/// S3 wire-server construction failures.
#[derive(Debug, Error)]
pub enum ServerError {
    /// Listening or accept I/O failed.
    #[error("S3 server I/O failed: {0}")]
    Io(#[from] std::io::Error),
    /// Server task terminated unexpectedly.
    #[error("S3 server task failed: {0}")]
    Join(#[from] tokio::task::JoinError),
    /// One or more accepted requests did not reach a typed outcome in time.
    #[error("S3 server shutdown exceeded the five-second in-flight drain bound")]
    DrainTimeout,
}

/// Stateless constructor for an S3 wire server.
#[derive(Debug)]
pub struct S3Server;

impl S3Server {
    /// Bind a protocol-characterization endpoint with an injected test backend.
    ///
    /// This entry point intentionally accepts caller-constructed commit and
    /// connection-loss outcomes. Use [`Self::bind_durable`] when provider state
    /// and fault evidence must be authoritative.
    ///
    /// Each accepted connection is served independently with shared backend and
    /// ledger state. Shutdown stops new accepts and then joins every in-flight
    /// connection, so a caller cannot inspect a supposedly closed run while a
    /// late provider transition or fault outcome is still being recorded.
    ///
    /// # Errors
    ///
    /// Returns [`ServerError::Io`] if the listener cannot be created.
    pub async fn bind(
        address: SocketAddr,
        backend: Arc<dyn S3Backend>,
    ) -> Result<RunningS3Server, ServerError> {
        Self::bind_backend(address, ServerBackend::ProtocolTest(backend)).await
    }

    /// Bind the durable local S3 endpoint. Port zero requests an ephemeral port.
    ///
    /// The durable envelope covers the companion operations needed by Praxis
    /// S3 Provision: `CreateBucket`, `HeadBucket`, bucket location, versioning,
    /// tagging, and encryption reads/writes (including tag deletion). Its exact
    /// empty-bucket cleanup companion exposes empty version/current-object lists
    /// and durable `DeleteBucket`; objects and pagination remain out of scope.
    /// `ListBuckets` remains `501 NotImplemented`. A successful create and any
    /// selected response loss are authorized and recorded by
    /// [`DurableS3Backend`] rather than by an injectable wire-test outcome.
    ///
    /// # Errors
    ///
    /// Returns [`ServerError::Io`] if the listener cannot be created.
    pub async fn bind_durable(
        address: SocketAddr,
        backend: Arc<DurableS3Backend>,
    ) -> Result<RunningS3Server, ServerError> {
        Self::bind_backend(address, ServerBackend::Durable(backend)).await
    }

    async fn bind_backend(
        address: SocketAddr,
        backend: ServerBackend,
    ) -> Result<RunningS3Server, ServerError> {
        let listener = TcpListener::bind(address).await?;
        let local_addr = listener.local_addr()?;
        let ledger = RequestLedger::default();
        let state = Arc::new(ServerState {
            backend,
            ledger: ledger.clone(),
            next_sequence: AtomicU64::new(1),
        });
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        let (stream, _) = accepted?;
                        let connection_state = Arc::clone(&state);
                        connections.spawn(async move {
                            let pending_response_loss = Arc::new(std::sync::Mutex::new(None));
                            let service_pending = Arc::clone(&pending_response_loss);
                            let observation_state = Arc::clone(&connection_state);
                            let service = service_fn(move |request| {
                                handle_request(
                                    request,
                                    Arc::clone(&connection_state),
                                    Arc::clone(&service_pending),
                                )
                            });
                            // A handler error is the intentional transport action
                            // for a modeled dropped-response fault. Hyper closes
                            // this connection without an HTTP response.
                            // Judy is a run-scoped verification endpoint, not a
                            // persistent development server. One response per
                            // connection prevents an SDK's idle keep-alive pool
                            // from becoming an in-flight run task at shutdown.
                            let mut connection = http1::Builder::new();
                            connection.keep_alive(false);
                            let closed = connection.serve_connection(TokioIo::new(stream), service).await;
                            if closed.is_err()
                                && let Ok(mut pending) = pending_response_loss.lock()
                                && let Some(attempt) = pending.take()
                                && let ServerBackend::Durable(backend) = &observation_state.backend
                            {
                                // No response value was returned to Hyper, and
                                // the connection future has now observed the
                                // intentional service error. This is the first
                                // point that can durably claim a zero-byte close.
                                crate::process_crash::reach(
                                    crate::process_crash::Point::BeforeEffectOutcome,
                                );
                                if backend.record_response_lost(&attempt).is_ok() {
                                    crate::process_crash::reach(
                                        crate::process_crash::Point::AfterEffectOutcome,
                                    );
                                }
                            }
                        });
                    }
                    joined = connections.join_next(), if !connections.is_empty() => {
                        if let Some(Err(error)) = joined {
                            return Err(std::io::Error::other(format!(
                                "S3 connection task failed: {error}"
                            )));
                        }
                    }
                }
            }
            // A durable transition may already be past its commit boundary.
            // Cancellation would make shutdown itself an unjournaled fault, so
            // wait for every accepted request to reach a typed wire outcome.
            while let Some(joined) = connections.join_next().await {
                if let Err(error) = joined {
                    return Err(std::io::Error::other(format!(
                        "S3 connection task failed during shutdown: {error}"
                    )));
                }
            }
            Ok::<(), std::io::Error>(())
        });
        Ok(RunningS3Server { local_addr, ledger, shutdown_tx, task })
    }
}

/// Handle for a running S3 wire server.
#[derive(Debug)]
pub struct RunningS3Server {
    local_addr: SocketAddr,
    ledger: RequestLedger,
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<Result<(), std::io::Error>>,
}

impl RunningS3Server {
    /// Bound socket address.
    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Path-style AWS SDK endpoint URL.
    #[must_use]
    pub fn endpoint(&self) -> String {
        format!("http://{}", self.local_addr)
    }

    /// A cloneable append-only request ledger.
    #[must_use]
    pub fn ledger(&self) -> RequestLedger {
        self.ledger.clone()
    }

    /// Stop accepting connections and wait for the listener task.
    ///
    /// # Errors
    ///
    /// Returns an error if the listener task panicked or its accept loop failed.
    pub async fn shutdown(self) -> Result<(), ServerError> {
        self.shutdown_with_drain_timeout(Duration::from_secs(5)).await
    }

    /// Testable implementation of the public fixed shutdown bound.
    async fn shutdown_with_drain_timeout(
        mut self,
        drain_timeout: Duration,
    ) -> Result<(), ServerError> {
        let _ = self.shutdown_tx.send(true);
        tokio::select! {
            joined = &mut self.task => {
                joined??;
                Ok(())
            }
            () = tokio::time::sleep(drain_timeout) => {
                // Aborting the listener also drops its JoinSet. Any durable
                // response-loss attempt without a connection observation stays
                // Ambiguous and therefore non-green after recovery.
                self.task.abort();
                let _ = self.task.await;
                Err(ServerError::DrainTimeout)
            }
        }
    }
}

#[derive(Debug)]
struct ServerState {
    backend: ServerBackend,
    ledger: RequestLedger,
    next_sequence: AtomicU64,
}

/// Separate test injection from the authoritative durable execution path.
#[derive(Debug)]
enum ServerBackend {
    /// Parser/renderer tests may synthesize any semantic or transport outcome.
    ProtocolTest(Arc<dyn S3Backend>),
    /// Production local state and fault authority belong to the emulator.
    Durable(Arc<DurableS3Backend>),
}

/// Drive one request through parse, semantic execution, evidence, and wire action.
async fn handle_request(
    request: Request<Incoming>,
    state: Arc<ServerState>,
    pending_response_loss: Arc<std::sync::Mutex<Option<crate::ResponseLossAttempt>>>,
) -> Result<Response<Full<Bytes>>, DropConnection> {
    // Relaxed ordering is sufficient: the counter provides uniqueness, while
    // the numeric sequence itself establishes ledger order. It does not publish
    // or synchronize backend state.
    let context = match &state.backend {
        ServerBackend::ProtocolTest(_) => {
            let sequence = state.next_sequence.fetch_add(1, Ordering::Relaxed);
            AwsRequestContext {
                request_id: format!("judy-{sequence:016x}"),
                receive_sequence: sequence,
            }
        }
        ServerBackend::Durable(backend) => backend.allocate_request_context().map_err(|_| {
            // Without a durable identity the request must never reach parsing or
            // provider state; closing is safer than inventing a volatile ID.
            DropConnection::new("durable_request_identity_allocation_failed")
        })?,
    };
    let sequence = context.receive_sequence;
    let request_id = context.request_id.clone();
    let method = request.method().to_string();
    let uri = request.uri().to_string();

    let parsed = match parse_request(request).await {
        Ok(parsed) => parsed,
        Err(error) => {
            // Parser failures never reach provider semantics and therefore can
            // never claim a committed transition.
            state.ledger.append(RequestRecord {
                sequence,
                request_id: request_id.clone(),
                method,
                uri,
                operation: "Unrecognized".to_owned(),
                bucket: None,
                outcome: LedgerOutcome::ProtocolError {
                    code: error.code.clone(),
                    status: error.status,
                },
                committed: false,
            });
            return Ok(render_error(&error, &request_id, false));
        }
    };

    let operation_name = parsed.operation.operation_name().to_owned();
    let bucket = parsed.operation.bucket().map(ToOwned::to_owned);
    match &state.backend {
        ServerBackend::ProtocolTest(backend) => handle_protocol_outcome(
            backend.execute(context, parsed.operation).await,
            RequestEvidence {
                sequence,
                request_id,
                method: parsed.method,
                uri: parsed.uri,
                operation: operation_name,
                bucket,
            },
            &state.ledger,
        ),
        ServerBackend::Durable(backend) => {
            let outcome = backend.execute(&context, parsed.operation);
            handle_durable_outcome(
                outcome,
                RequestEvidence {
                    sequence,
                    request_id,
                    method: parsed.method,
                    uri: parsed.uri,
                    operation: operation_name,
                    bucket,
                },
                &state.ledger,
                &pending_response_loss,
            )
        }
    }
}

#[cfg(test)]
mod shutdown_tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpStream,
        sync::Notify,
    };

    use super::*;
    use crate::{BackendFuture, S3Outcome, S3Request};

    #[derive(Debug)]
    struct BlockingBackend {
        entered: Arc<Notify>,
    }

    #[derive(Debug)]
    struct ImmediateBackend;

    impl S3Backend for ImmediateBackend {
        fn execute(&self, _context: AwsRequestContext, _request: S3Request) -> BackendFuture<'_> {
            Box::pin(async {
                S3Outcome::Respond {
                    result: Ok(crate::S3Response::ListBuckets { buckets: Vec::new() }),
                    committed: false,
                }
            })
        }
    }

    #[tokio::test]
    async fn ordinary_response_closes_idle_keep_alive_before_bounded_shutdown() {
        let server = S3Server::bind(
            (std::net::Ipv4Addr::LOCALHOST, 0).into(),
            Arc::new(ImmediateBackend) as Arc<dyn S3Backend>,
        )
        .await
        .expect("server should bind");
        let mut retained_socket =
            TcpStream::connect(server.local_addr()).await.expect("client should connect");
        retained_socket
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .expect("keep-alive request should send");
        let mut response = Vec::new();
        tokio::time::timeout(
            Duration::from_millis(250),
            retained_socket.read_to_end(&mut response),
        )
        .await
        .expect("server should close an otherwise idle pooled connection")
        .expect("response should read");
        let response = String::from_utf8(response).expect("response should be UTF-8");
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");

        server
            .shutdown_with_drain_timeout(Duration::from_millis(100))
            .await
            .expect("completed response must not block shutdown");
        drop(retained_socket);
    }

    impl S3Backend for BlockingBackend {
        fn execute(&self, _context: AwsRequestContext, _request: S3Request) -> BackendFuture<'_> {
            Box::pin(async move {
                self.entered.notify_one();
                std::future::pending::<S3Outcome>().await
            })
        }
    }

    #[tokio::test]
    async fn shutdown_returns_non_green_after_its_bounded_in_flight_drain() {
        let entered = Arc::new(Notify::new());
        let backend = Arc::new(BlockingBackend { entered: Arc::clone(&entered) });
        let server = S3Server::bind(
            (std::net::Ipv4Addr::LOCALHOST, 0).into(),
            backend as Arc<dyn S3Backend>,
        )
        .await
        .expect("server should bind");
        let mut client =
            TcpStream::connect(server.local_addr()).await.expect("client should connect");
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .expect("request should send");
        entered.notified().await;

        assert!(matches!(
            server.shutdown_with_drain_timeout(Duration::from_millis(20)).await,
            Err(ServerError::DrainTimeout)
        ));
        drop(client);
    }
}
