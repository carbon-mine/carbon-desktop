use std::time::Duration;

use super::{decide, Failure, Recovery, RetryPolicy};

const CATALOG: RetryPolicy = RetryPolicy::catalog();

fn retry(seconds: u64) -> Recovery {
    Recovery::Retry {
        after: Duration::from_secs(seconds),
    }
}

fn rate_limited(seconds: Option<u64>) -> Failure {
    Failure::RateLimited {
        retry_after: seconds.map(Duration::from_secs),
    }
}

#[test]
fn every_variant_has_a_policy_outcome() {
    for failure in [
        Failure::Withdrawn,
        Failure::NotFound,
        Failure::Integrity,
        Failure::Cancelled,
        Failure::Storage,
    ] {
        assert!(failure.is_terminal());
        for attempt in [0, 1, 2, u32::MAX] {
            assert_eq!(decide(failure, attempt, CATALOG), Recovery::Terminal);
        }
    }

    for failure in [
        Failure::Offline,
        Failure::Timeout,
        Failure::Transport,
        Failure::ServerError { status: 503 },
    ] {
        assert!(!failure.is_terminal());
        assert_eq!(decide(failure, 0, CATALOG), retry(60));
        assert_eq!(decide(failure, 1, CATALOG), retry(60));
        assert_eq!(decide(failure, 2, CATALOG), retry(60));
        assert_eq!(decide(failure, 3, CATALOG), Recovery::Terminal);
    }
}

#[test]
fn withdrawal_never_retries_and_is_distinct_from_not_found() {
    assert_eq!(decide(Failure::Withdrawn, 1, CATALOG), Recovery::Terminal);
    assert_eq!(decide(Failure::NotFound, 1, CATALOG), Recovery::Terminal);
    assert_ne!(Failure::Withdrawn, Failure::NotFound);
    assert_ne!(
        Failure::Withdrawn.to_string(),
        Failure::NotFound.to_string()
    );
}

#[test]
fn rate_limit_uses_retry_after_or_the_floor() {
    assert_eq!(decide(rate_limited(None), 1, CATALOG), retry(30));
    assert_eq!(decide(rate_limited(Some(5)), 1, CATALOG), retry(30));
    assert_eq!(decide(rate_limited(Some(30)), 1, CATALOG), retry(30));
    assert_eq!(decide(rate_limited(Some(45)), 1, CATALOG), retry(45));
    assert_eq!(
        decide(rate_limited(Some(121)), 1, CATALOG),
        Recovery::Terminal
    );
    assert_eq!(
        decide(rate_limited(Some(u64::MAX)), 1, CATALOG),
        Recovery::Terminal
    );
}

#[test]
fn rate_limit_retries_remain_bounded() {
    assert_eq!(decide(rate_limited(None), 2, CATALOG), retry(30));
    assert_eq!(decide(rate_limited(None), 3, CATALOG), Recovery::Terminal);
}

#[test]
fn attempt_budget_is_bounded_and_normalised() {
    assert_eq!(
        decide(Failure::Transport, u32::MAX, CATALOG),
        Recovery::Terminal
    );
    assert_eq!(CATALOG.max_attempts(), 3);

    let once = RetryPolicy::new(1, Duration::ZERO, Duration::ZERO, Duration::ZERO);
    assert_eq!(once.max_attempts(), 1);
    assert_eq!(decide(Failure::Timeout, 1, once), Recovery::Terminal);

    let zero = RetryPolicy::new(0, Duration::ZERO, Duration::ZERO, Duration::ZERO);
    assert_eq!(zero.max_attempts(), 1);
    assert_eq!(decide(Failure::Offline, 0, zero), Recovery::Terminal);
}

#[test]
fn single_retry_is_immediate_and_bounded() {
    let policy = RetryPolicy::single_retry();
    assert_eq!(policy.max_attempts(), 2);
    assert_eq!(policy.rate_limit_floor(), Duration::ZERO);
    assert_eq!(policy.backoff_floor(), Duration::ZERO);
    assert_eq!(policy.max_wait(), Duration::ZERO);

    assert_eq!(decide(Failure::Transport, 1, policy), retry(0));
    assert_eq!(
        decide(Failure::ServerError { status: 500 }, 1, policy),
        retry(0)
    );
    assert_eq!(decide(rate_limited(None), 1, policy), retry(0));
    assert_eq!(decide(rate_limited(Some(1)), 1, policy), Recovery::Terminal);
    assert_eq!(
        decide(Failure::ServerError { status: 500 }, 2, policy),
        Recovery::Terminal
    );
    assert_eq!(decide(Failure::Cancelled, 1, policy), Recovery::Terminal);
}

#[test]
fn catalog_policy_floors_are_the_documented_values() {
    assert_eq!(CATALOG.max_attempts(), 3);
    assert_eq!(CATALOG.rate_limit_floor(), Duration::from_secs(30));
    assert_eq!(CATALOG.backoff_floor(), Duration::from_secs(60));
    assert_eq!(CATALOG.max_wait(), Duration::from_secs(120));
}

#[test]
fn recovery_reports_its_wait() {
    assert!(retry(0).is_retry());
    assert_eq!(retry(45).retry_after(), Some(Duration::from_secs(45)));
    assert!(!Recovery::Terminal.is_retry());
    assert_eq!(Recovery::Terminal.retry_after(), None);
}

#[test]
fn display_is_stable_and_never_surfaces_provider_text() {
    let failures = [
        Failure::Offline,
        Failure::Timeout,
        Failure::Transport,
        rate_limited(None),
        Failure::ServerError { status: 500 },
        Failure::ServerError { status: 503 },
        Failure::Withdrawn,
        Failure::NotFound,
        Failure::Integrity,
        Failure::Cancelled,
        Failure::Storage,
    ];
    let messages = failures.map(|failure| failure.to_string());

    for message in messages {
        assert!(!message.is_empty());
        assert!(!message.contains("http"), "{message}");
        assert!(!message.contains("Failure"), "{message}");
    }

    let first = Failure::Offline.to_string();
    assert_eq!(first, Failure::Offline.to_string());
    assert_ne!(Failure::Offline.to_string(), Failure::Transport.to_string());
}

#[test]
fn failure_is_a_standard_error() {
    fn assert_error<Error: std::error::Error>() {}

    assert_error::<Failure>();
}
