use std::time::Duration;

use super::{Origin, Reply};

#[test]
fn scripts_statuses_headers_and_bodies_in_order() {
    let origin = Origin::start([
        Reply::new(429).retry_after(30),
        Reply::new(200).body(b"verified".to_vec()),
    ])
    .unwrap();

    let first = origin.get("/version").unwrap();
    assert_eq!(first.status, 429);
    assert_eq!(first.header("Retry-After"), Some("30"));
    assert!(first.is_complete());
    assert_eq!(origin.requests(), 1);

    let second = origin.get("/version").unwrap();
    assert_eq!(second.status, 200);
    assert_eq!(second.body, b"verified".to_vec());
    assert_eq!(origin.requests(), 2);

    let third = origin.get("/version").unwrap();
    assert_eq!(third.status, 200);
    assert_eq!(third.body, b"verified".to_vec());
    assert_eq!(origin.requests(), 3);
    assert_eq!(origin.response_body_bytes(), 16);
}

#[test]
fn last_reply_repeats_after_the_script_is_exhausted() {
    let origin = Origin::start([Reply::new(410), Reply::new(404)]).unwrap();

    assert_eq!(origin.get("/a").unwrap().status, 410);
    assert_eq!(origin.get("/a").unwrap().status, 404);
    assert_eq!(origin.get("/a").unwrap().status, 404);
    assert_eq!(origin.requests(), 3);
}

#[test]
fn truncated_body_is_shorter_than_the_declared_length() {
    let origin = Origin::start([Reply::new(200)
        .body(b"0123456789".to_vec())
        .truncate_after(4)])
    .unwrap();

    let exchange = origin.get("/file").unwrap();
    assert_eq!(exchange.declared_length, Some(10));
    assert_eq!(exchange.body, b"0123".to_vec());
    assert!(!exchange.is_complete());
    assert_eq!(origin.response_body_bytes(), 4);
}

#[test]
fn dropped_connection_after_headers_yields_no_body() {
    let origin = Origin::start([Reply::new(200)
        .body(b"payload".to_vec())
        .drop_after_headers()])
    .unwrap();

    let exchange = origin.get("/file").unwrap();
    assert_eq!(exchange.status, 200);
    assert_eq!(exchange.declared_length, Some(7));
    assert!(exchange.body.is_empty());
    assert!(!exchange.is_complete());
    assert_eq!(origin.response_body_bytes(), 0);
}

#[test]
fn declared_length_mismatch_is_observable() {
    let origin = Origin::start([Reply::new(200).body(b"abc".to_vec()).declared_length(9)]).unwrap();

    let exchange = origin.get("/file").unwrap();
    assert_eq!(exchange.declared_length, Some(9));
    assert_eq!(exchange.body, b"abc".to_vec());
    assert!(!exchange.is_complete());
}

#[test]
fn stalled_body_returns_only_the_prefix() {
    let origin = Origin::start([Reply::new(200)
        .body(b"abcdef".to_vec())
        .stall_after(2, Duration::from_millis(20))])
    .unwrap();

    let exchange = origin.get("/file").unwrap();
    assert_eq!(exchange.body, b"ab".to_vec());
    assert!(!exchange.is_complete());
    assert_eq!(origin.response_body_bytes(), 2);
}

#[test]
fn counters_and_records_cover_each_request() {
    let origin = Origin::start([Reply::new(500), Reply::new(200).body(b"ok".to_vec())]).unwrap();

    assert_eq!(origin.get("meta").unwrap().status, 500);
    assert_eq!(origin.get("/meta").unwrap().status, 200);
    assert_eq!(origin.requests(), 2);
    assert_eq!(origin.response_body_bytes(), 2);
    assert_eq!(origin.request_body_bytes(), 0);

    let records = origin.records();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].method, "GET");
    assert_eq!(records[0].path, "/meta");
    assert_eq!(records[0].status, 500);
    assert_eq!(records[1].path, "/meta");
    assert_eq!(records[1].status, 200);
    assert!(records[0].headers.contains_key("host"));
    assert_eq!(
        records[1].headers.get("connection").map(String::as_str),
        Some("close")
    );
}

#[test]
fn loopback_url_is_absolute() {
    let origin = Origin::start([Reply::new(200)]).unwrap();

    assert!(origin.base_url().starts_with("http://127.0.0.1:"));
    assert_eq!(origin.url("x"), format!("{}/x", origin.base_url()));
    assert_eq!(origin.url("/x"), origin.url("x"));
    assert_eq!(origin.url("/x"), format!("{}/x", origin.base_url()));
}
