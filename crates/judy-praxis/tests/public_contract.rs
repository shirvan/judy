//! Fake-loopback characterization of the exact Praxis public HTTP boundary.

use std::{collections::VecDeque, sync::Arc};

use judy_praxis::{
    AccountConfiguration, AdapterError, ApplyRequest, LocalHttpEndpoint, PraxisClient,
};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpListener,
    sync::Mutex,
};

const OVERSIZE_RESPONSE_BYTES: usize = 4 * 1_024 * 1_024 + 1;

#[derive(Debug)]
struct Exchange {
    path: &'static str,
    request: Option<Value>,
    status: u16,
    response: String,
}

async fn fake_praxis(exchanges: Vec<Exchange>) -> (LocalHttpEndpoint, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("fake Praxis should bind");
    let endpoint = LocalHttpEndpoint::parse(&format!(
        "http://127.0.0.1:{}",
        listener.local_addr().expect("address should exist").port()
    ))
    .expect("fake endpoint should parse");
    let expected = Arc::new(Mutex::new(VecDeque::from(exchanges)));
    let task = tokio::spawn(async move {
        loop {
            if expected.lock().await.is_empty() {
                break;
            }
            let (mut stream, _) = listener.accept().await.expect("client should connect");
            let mut bytes = Vec::new();
            let header_end = loop {
                let mut buffer = [0_u8; 1024];
                let read = stream.read(&mut buffer).await.expect("request should read");
                assert!(read > 0, "request ended before headers");
                bytes.extend_from_slice(&buffer[..read]);
                if let Some(index) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                    break index + 4;
                }
            };
            let headers = String::from_utf8(bytes[..header_end].to_vec())
                .expect("request headers should be UTF-8");
            let content_length = headers
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .map(str::trim)
                        .map(str::to_owned)
                })
                .map_or(0, |value| value.parse::<usize>().expect("content length should parse"));
            while bytes.len() - header_end < content_length {
                let mut buffer = [0_u8; 1024];
                let read = stream.read(&mut buffer).await.expect("body should read");
                assert!(read > 0, "request ended before body");
                bytes.extend_from_slice(&buffer[..read]);
            }
            let exchange = expected.lock().await.pop_front().expect("exchange should exist");
            let request_line = headers.lines().next().expect("request line should exist");
            assert_eq!(request_line, format!("POST {} HTTP/1.1", exchange.path));
            if let Some(expected_request) = exchange.request {
                assert!(headers.to_ascii_lowercase().contains("content-type: application/json"));
                let body: Value = serde_json::from_slice(
                    &bytes[header_end..header_end.saturating_add(content_length)],
                )
                .expect("request body should be JSON");
                assert_eq!(body, expected_request);
            } else {
                assert_eq!(content_length, 0, "Restate Void input must contain zero bytes");
                assert!(
                    !headers.to_ascii_lowercase().contains("content-type:"),
                    "Restate Void input must omit Content-Type"
                );
            }
            let reason = if exchange.status == 200 { "OK" } else { "Bad Request" };
            let response = format!(
                "HTTP/1.1 {} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                exchange.status,
                exchange.response.len(),
                exchange.response
            );
            if let Err(error) = stream.write_all(response.as_bytes()).await {
                // The bounded client closes an oversized body as soon as the
                // limit is crossed. Only that fixture may end this write.
                assert!(
                    exchange.response.len() >= OVERSIZE_RESPONSE_BYTES,
                    "ordinary response should write: {error}"
                );
            }
            let _ = stream.shutdown().await;
        }
    });
    (endpoint, task)
}

fn complete_contract_exchanges(detail: &Value) -> Vec<Exchange> {
    vec![
        Exchange {
            path: "/AuthService/judy-alpha/Configure",
            request: Some(json!({"config":{"region":"us-west-2","credentialSource":"static",
                "accessKeyId":"judy","secretAccessKey":"secret",
                "endpointUrl":"http://host.docker.internal:4567"}})),
            status: 200,
            // Restate's successful Go Void handler returns no response bytes.
            response: String::new(),
        },
        Exchange {
            path: "/PraxisCommandService/Apply",
            request: Some(json!({"template":"resources: {}","deploymentKey":"alpha","account":"judy-alpha"})),
            status: 200,
            response: json!({"deploymentKey":"alpha","status":"Running"}).to_string(),
        },
        Exchange {
            path: "/DeploymentStateObj/alpha/GetDetail",
            request: None,
            status: 200,
            response: detail.to_string(),
        },
        Exchange {
            path: "/DeploymentEventStore/alpha/ListSince",
            request: Some(json!(0)),
            status: 200,
            response: json!([
                {"sequence":1,"event":{"specversion":"1.0","type":"dev.praxis.resource.ready"}},
                {"sequence":2,"event":{"specversion":"1.0","type":"dev.praxis.deployment.completed"}}
            ]).to_string(),
        },
        Exchange {
            path: "/DeploymentEventStore/alpha/Count",
            request: None,
            status: 200,
            response: "2".to_owned(),
        },
        Exchange {
            path: "/S3Bucket/judy-alpha-bucket/GetStatus",
            request: None,
            status: 200,
            response: json!({"status":"Ready","mode":"Managed","generation":1}).to_string(),
        },
        Exchange {
            path: "/S3Bucket/judy-alpha-bucket/Reconcile",
            request: None,
            status: 200,
            response: json!({"drift":false,"correcting":false,"conditions":[
                {"type":"Healthy","status":"True","reason":"Exists","lastTransitionTime":"2026-01-01T00:00:02Z"},
                {"type":"DriftFree","status":"True","reason":"InSync","lastTransitionTime":"2026-01-01T00:00:02Z"}
            ]}).to_string(),
        },
        Exchange {
            path: "/PraxisCommandService/DeleteDeployment",
            request: Some(json!({"deploymentKey":"alpha","force":false})),
            status: 200,
            response: json!({"deploymentKey":"alpha","status":"Deleting"}).to_string(),
        },
    ]
}

#[tokio::test]
async fn complete_public_contract_uses_only_declared_endpoints() {
    let detail = json!({
        "key":"alpha","status":"Complete","templatePath":"inline://template.cue",
        "resources":[{"name":"bucket","kind":"S3Bucket","key":"judy-alpha-bucket",
          "status":"Ready","outputs":{"bucketName":"judy-alpha-bucket","region":"us-west-2"},
          "conditions":[]}],"createdAt":"2026-01-01T00:00:00Z","updatedAt":"2026-01-01T00:00:01Z"
    });
    let (endpoint, server) = fake_praxis(complete_contract_exchanges(&detail)).await;
    let client = PraxisClient::new(endpoint);
    client
        .configure_account(
            "judy-alpha",
            &AccountConfiguration {
                region: "us-west-2".to_owned(),
                access_key_id: "judy".to_owned(),
                secret_access_key: "secret".to_owned(),
                aws_endpoint: LocalHttpEndpoint::parse("http://host.docker.internal:4567")
                    .expect("AWS endpoint should parse"),
            },
        )
        .await
        .expect("account should configure");
    let apply = client
        .apply(&ApplyRequest {
            template: "resources: {}".to_owned(),
            deployment_key: "alpha".to_owned(),
            account: "judy-alpha".to_owned(),
        })
        .await
        .expect("apply should succeed");
    assert_eq!(apply.deployment_key, "alpha");
    assert_eq!(
        client.get_deployment("alpha").await.expect("detail should read"),
        serde_json::from_value(detail).expect("fixture should decode")
    );
    let events = client.list_events_since("alpha", 0).await.expect("events should read");
    assert_eq!(events.next_cursor(), 2);
    assert_eq!(events.events().len(), 2);
    assert_eq!(client.event_count("alpha").await.expect("count should read"), 2);
    assert_eq!(
        client.get_s3_status("judy-alpha-bucket").await.expect("status should read").status,
        "Ready"
    );
    let reconcile = client.reconcile_s3("judy-alpha-bucket").await.expect("reconcile should run");
    assert!(!reconcile.drift);
    assert_eq!(reconcile.conditions.len(), 2);
    assert_eq!(
        client.delete_deployment("alpha", false).await.expect("delete should queue").status,
        "Deleting"
    );
    server.await.expect("fake server should finish");
}

#[tokio::test]
async fn event_cursor_gap_or_duplicate_is_non_green() {
    let (endpoint, server) = fake_praxis(vec![
        Exchange {
            path: "/DeploymentEventStore/alpha/ListSince",
            request: Some(json!(4)),
            status: 200,
            response: json!([{"sequence":6,"event":{"type":"gap"}}]).to_string(),
        },
        Exchange {
            path: "/DeploymentEventStore/alpha/ListSince",
            request: Some(json!(4)),
            status: 200,
            response: json!([{"sequence":4,"event":{"type":"duplicate"}}]).to_string(),
        },
        Exchange {
            path: "/DeploymentEventStore/alpha/ListSince",
            request: Some(json!(7)),
            status: 200,
            response: "[]".to_owned(),
        },
    ])
    .await;
    let client = PraxisClient::new(endpoint);
    let error = client.list_events_since("alpha", 4).await.expect_err("gap must fail");
    assert!(matches!(error, AdapterError::EventCursorGap { expected: 5, observed: 6 }));
    let error = client.list_events_since("alpha", 4).await.expect_err("duplicate must fail");
    assert!(matches!(error, AdapterError::EventCursorGap { expected: 5, observed: 4 }));
    assert_eq!(
        client
            .list_events_since("alpha", 7)
            .await
            .expect("empty page should be valid")
            .next_cursor(),
        7,
        "empty page must preserve the caller's cursor"
    );
    server.await.expect("fake server should finish");
}

#[tokio::test]
async fn unknown_response_fields_fail_closed() {
    let (endpoint, server) = fake_praxis(vec![Exchange {
        path: "/S3Bucket/bucket/GetStatus",
        request: None,
        status: 200,
        response: json!({"status":"Ready","mode":"Managed","generation":1,"invented":true})
            .to_string(),
    }])
    .await;
    assert!(matches!(
        PraxisClient::new(endpoint).get_s3_status("bucket").await,
        Err(AdapterError::InvalidJson(_))
    ));
    server.await.expect("fake server should finish");
}

#[tokio::test]
async fn non_success_body_is_bounded_and_explained() {
    let (endpoint, server) = fake_praxis(vec![Exchange {
        path: "/DeploymentStateObj/missing/GetDetail",
        request: None,
        status: 400,
        response: json!({"message":"not found"}).to_string(),
    }])
    .await;
    let error = PraxisClient::new(endpoint)
        .get_deployment("missing")
        .await
        .expect_err("HTTP error should fail");
    assert!(matches!(error, AdapterError::HttpStatus { status: 400, .. }));
    server.await.expect("fake server should finish");
}

#[tokio::test]
async fn recovery_probe_distinguishes_exact_null_from_a_malformed_detail() {
    let (endpoint, server) = fake_praxis(vec![
        Exchange {
            path: "/DeploymentStateObj/missing/GetDetail",
            request: None,
            status: 200,
            response: "null".to_owned(),
        },
        Exchange {
            path: "/DeploymentStateObj/malformed/GetDetail",
            request: None,
            status: 200,
            response: json!({"status":"Complete"}).to_string(),
        },
    ])
    .await;
    let client = PraxisClient::new(endpoint);
    assert_eq!(client.find_deployment("missing").await.expect("null is exact absence"), None);
    assert!(matches!(client.find_deployment("malformed").await, Err(AdapterError::InvalidJson(_))));
    server.await.expect("fake server should finish");
}

#[tokio::test]
async fn successful_response_cannot_exceed_the_allocation_bound() {
    let (endpoint, server) = fake_praxis(vec![Exchange {
        path: "/S3Bucket/bucket/GetStatus",
        request: None,
        status: 200,
        response: "x".repeat(OVERSIZE_RESPONSE_BYTES),
    }])
    .await;
    assert!(matches!(
        PraxisClient::new(endpoint).get_s3_status("bucket").await,
        Err(AdapterError::ResponseTooLarge { limit: 4_194_304 })
    ));
    server.await.expect("fake server should finish");
}
