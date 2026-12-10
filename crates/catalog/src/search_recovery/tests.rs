use super::*;
use crate::{SearchTransportError, SearchTransportResponse};
use carbon_compat::ContentKind;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

type Reply = Result<SearchTransportResponse, SearchTransportError>;

struct Script<'a> {
    replies: RefCell<VecDeque<Reply>>,
    timeouts: &'a RefCell<Vec<Duration>>,
}

impl SearchTransport for Script<'_> {
    fn get(&self, _: &SearchDescriptor, timeout: Duration) -> Reply {
        self.timeouts.borrow_mut().push(timeout);
        self.replies
            .borrow_mut()
            .pop_front()
            .expect("unexpected retry")
    }
}

fn reply(status: u16, after: Option<u64>) -> Reply {
    Ok(SearchTransportResponse::with_retry_after(
        status,
        Vec::new(),
        after.map(Duration::from_secs),
    ))
}

fn exercise(
    replies: Vec<Reply>,
    budget: u64,
    cancel_at: Option<Duration>,
) -> (
    Result<SearchAttempt, SearchRecoveryError>,
    Duration,
    Vec<Duration>,
) {
    let start = Instant::now();
    let elapsed = Cell::new(Duration::ZERO);
    let cancelled = AtomicBool::new(cancel_at == Some(Duration::ZERO));
    let timeouts = RefCell::new(Vec::new());
    let service = SearchService::new(Script {
        replies: RefCell::new(replies.into()),
        timeouts: &timeouts,
    });
    let request = SearchDescriptor::new("test", ContentKind::Mod, None, None, 0, 1).unwrap();
    let result = run(
        &service,
        &request,
        start + Duration::from_secs(budget),
        &cancelled,
        || start + elapsed.get(),
        |duration| {
            elapsed.set(elapsed.get() + duration);
            if cancel_at.is_some_and(|limit| elapsed.get() >= limit) {
                cancelled.store(true, Ordering::Release);
            }
        },
    );
    (result, elapsed.get(), timeouts.into_inner())
}

#[test]
fn rate_limit_cools_down_once_without_requesting_again() {
    for (hint, wait) in [
        (None, 30),
        (Some(0), 30),
        (Some(37), 37),
        (Some(u64::MAX), 0),
    ] {
        let (result, elapsed, timeouts) = exercise(vec![reply(429, hint)], 100, None);
        assert_eq!(result.unwrap().response(), &SearchResponse::RateLimited);
        assert_eq!(elapsed, Duration::from_secs(wait));
        assert_eq!(timeouts, [SEARCH_REQUEST_TIMEOUT]);
    }
}

#[test]
fn temporary_failure_retries_once_with_the_remaining_request_budget() {
    for (first, wait) in [
        (reply(503, Some(72)), 72),
        (Err(SearchTransportError::Unavailable), 60),
    ] {
        let (result, elapsed, timeouts) = exercise(vec![first, reply(503, None)], wait + 2, None);
        assert_eq!(
            result.unwrap().response(),
            &SearchResponse::ProviderUnavailable
        );
        assert_eq!(elapsed, Duration::from_secs(wait));
        assert_eq!(timeouts, [SEARCH_REQUEST_TIMEOUT, Duration::from_secs(2)]);
    }
}

#[test]
fn cancellation_stops_before_request_and_during_cooldown() {
    for status in [429, 503] {
        for millis in [0, 150] {
            let (result, elapsed, timeouts) = exercise(
                vec![reply(status, None)],
                100,
                Some(Duration::from_millis(millis)),
            );
            assert_eq!(result.unwrap_err(), SearchRecoveryError::Cancelled);
            assert_eq!(timeouts.len(), usize::from(millis != 0));
            assert!(elapsed <= Duration::from_millis(millis + 100));
        }
    }
}

#[test]
fn terminal_status_or_insufficient_budget_never_waits_or_retries() {
    for (status, budget, expected) in [
        (410, 100, SearchResponse::ClientUpdateRequired),
        (404, 100, SearchResponse::Rejected(404)),
        (429, 30, SearchResponse::RateLimited),
        (500, 20, SearchResponse::ProviderUnavailable),
    ] {
        let (result, elapsed, timeouts) = exercise(vec![reply(status, None)], budget, None);
        assert_eq!(result.unwrap().response(), &expected);
        assert_eq!(elapsed, Duration::ZERO);
        assert_eq!(timeouts.len(), 1);
    }
    let (result, _, timeouts) = exercise(vec![], 0, None);
    assert_eq!(result.unwrap_err(), SearchRecoveryError::DeadlineElapsed);
    assert!(timeouts.is_empty());
}

#[test]
fn successful_retry_parses_the_page_and_transport_failures_stay_typed() {
    let page = Ok(SearchTransportResponse::new(
        200,
        br#"{"hits":[],"offset":0,"limit":1,"total_hits":0}"#.to_vec(),
    ));
    let (result, _, timeouts) = exercise(vec![reply(502, None), page], 90, None);
    assert!(matches!(
        result.unwrap().response(),
        SearchResponse::Page(_)
    ));
    assert_eq!(timeouts.len(), 2);
    for (first, expected) in [
        (
            Err(SearchTransportError::ResponseTooLarge),
            SearchServiceError::ResponseTooLarge,
        ),
        (
            reply(200, None),
            SearchServiceError::Response(crate::SearchResponseError::Page(
                crate::SearchError::MalformedResponse,
            )),
        ),
    ] {
        let (result, elapsed, timeouts) = exercise(vec![first], 90, None);
        assert_eq!(result.unwrap_err(), SearchRecoveryError::Search(expected));
        assert!(elapsed.is_zero());
        assert_eq!(timeouts.len(), 1);
    }
}

#[test]
fn cancellation_during_a_blocking_request_discards_the_result() {
    struct CancelDuringGet<'a>(&'a AtomicBool);
    impl SearchTransport for CancelDuringGet<'_> {
        fn get(&self, _: &SearchDescriptor, _: Duration) -> Reply {
            self.0.store(true, Ordering::Release);
            reply(410, None)
        }
    }
    let flag = AtomicBool::new(false);
    let request = SearchDescriptor::new("test", ContentKind::Mod, None, None, 0, 1).unwrap();
    let result = search_with_recovery(
        &SearchService::new(CancelDuringGet(&flag)),
        &request,
        Instant::now() + Duration::from_secs(10),
        &flag,
    );
    assert_eq!(result.unwrap_err(), SearchRecoveryError::Cancelled);
}
