//! Cross-crate use of the test-only fault origin.
//!
//! `carbon-store` keeps the origin as a development dependency only, so a
//! release build of the workspace does not compile or link it.

use std::time::Duration;

use carbon_test_origin::{Origin, Reply};

#[test]
fn rate_limit_then_success_is_scripted_and_counted() {
    let origin = Origin::start([
        Reply::new(429).retry_after(30),
        Reply::new(200).body(b"version metadata".to_vec()),
    ])
    .unwrap();

    let first = origin.get("/version_manifest_v2.json").unwrap();
    assert_eq!(first.status, 429);
    assert_eq!(first.header("retry-after"), Some("30"));
    assert_eq!(origin.requests(), 1);

    let second = origin.get("/version_manifest_v2.json").unwrap();
    assert_eq!(second.status, 200);
    assert_eq!(second.body, b"version metadata".to_vec());
    assert_eq!(origin.requests(), 2);
}

#[test]
fn withdrawal_and_missing_are_distinct_terminal_responses() {
    let origin = Origin::start([Reply::new(410), Reply::new(404)]).unwrap();

    assert_eq!(origin.get("/withdrawn").unwrap().status, 410);
    assert_eq!(origin.get("/missing").unwrap().status, 404);
    assert_eq!(origin.records()[0].status, 410);
    assert_eq!(origin.records()[1].status, 404);
}

#[test]
fn truncated_transfer_is_observable_and_never_complete() {
    let origin = Origin::start([Reply::new(200).body(vec![7; 32]).truncate_after(8)]).unwrap();

    let exchange = origin.get("/object").unwrap();
    assert_eq!(exchange.declared_length, Some(32));
    assert_eq!(exchange.body.len(), 8);
    assert!(!exchange.is_complete());
    assert_eq!(origin.response_body_bytes(), 8);
}

#[test]
fn stalled_body_stops_at_the_scripted_prefix() {
    let origin = Origin::start([Reply::new(200)
        .body(vec![1; 16])
        .stall_after(4, Duration::from_millis(20))])
    .unwrap();

    let exchange = origin.get("/object").unwrap();
    assert_eq!(exchange.body.len(), 4);
    assert!(!exchange.is_complete());
}
