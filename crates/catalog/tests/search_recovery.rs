//! Offline integration witness for the public search recovery operation.
//!
//! These tests consume [`carbon_catalog::search_recovery::search_with_recovery`]
//! from outside the crate through the already-public transport seam. The
//! scripted transport never opens a socket, resolves a name, reads a file or
//! consults the environment. The virtual-clock unit tests inside the crate keep
//! ownership of the retry-schedule matrix; this file only proves the public
//! contract across a real deadline and a real cancellation flag.

use carbon_catalog::search_recovery::{search_with_recovery, SearchRecoveryError};
use carbon_catalog::{
    SearchAttempt, SearchDescriptor, SearchResponse, SearchService, SearchTransport,
    SearchTransportError, SearchTransportResponse, SEARCH_REQUEST_TIMEOUT,
};
use carbon_compat::failure::RetryPolicy;
use carbon_compat::ContentKind;
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};

type Reply = Result<SearchTransportResponse, SearchTransportError>;

#[derive(Default)]
struct ScriptState {
    replies: RefCell<VecDeque<Reply>>,
    requests: Cell<usize>,
    timeouts: RefCell<Vec<Duration>>,
    served: RefCell<Option<mpsc::Sender<()>>>,
}

/// In-process scripted transport. It hands out one prepared reply per request,
/// counts requests, records the timeout each request asked for, and can notify
/// a test when a reply has been served.
#[derive(Clone, Default)]
struct Script {
    state: Rc<ScriptState>,
}

impl Script {
    fn new(replies: Vec<Reply>) -> Self {
        Self {
            state: Rc::new(ScriptState {
                replies: RefCell::new(replies.into()),
                ..ScriptState::default()
            }),
        }
    }

    fn with_notifier(self, notifier: mpsc::Sender<()>) -> Self {
        *self.state.served.borrow_mut() = Some(notifier);
        self
    }

    fn requests(&self) -> usize {
        self.state.requests.get()
    }

    fn timeouts(&self) -> Vec<Duration> {
        self.state.timeouts.borrow().clone()
    }
}

impl SearchTransport for Script {
    fn get(
        &self,
        _: &SearchDescriptor,
        timeout: Duration,
    ) -> Result<SearchTransportResponse, SearchTransportError> {
        self.state.requests.set(self.state.requests.get() + 1);
        self.state.timeouts.borrow_mut().push(timeout);
        let reply = self
            .state
            .replies
            .borrow_mut()
            .pop_front()
            .expect("the operation requested more replies than the script holds");
        if let Some(notifier) = self.state.served.borrow().as_ref() {
            let _ = notifier.send(());
        }
        reply
    }
}

fn descriptor(offset: u64, limit: u64) -> SearchDescriptor {
    SearchDescriptor::new(
        "synthetic forest",
        ContentKind::Mod,
        None,
        None,
        offset,
        limit,
    )
    .unwrap()
}

fn page_body(offset: u64, limit: u64, total_hits: u64) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "hits": [{
            "project_id": "P8xYz123",
            "project_type": "mod",
            "title": "Synthetic forest",
            "description": "A synthetic project.",
            "author": "fixture_author"
        }],
        "offset": offset,
        "limit": limit,
        "total_hits": total_hits
    }))
    .unwrap()
}

fn status_reply(status: u16) -> Reply {
    Ok(SearchTransportResponse::new(status, Vec::new()))
}

#[test]
fn terminal_statuses_make_exactly_one_request() {
    for (status, expected) in [
        (410, SearchResponse::ClientUpdateRequired),
        (404, SearchResponse::Rejected(404)),
    ] {
        let script = Script::new(vec![status_reply(status)]);
        let service = SearchService::new(script.clone());

        let result = search_with_recovery(
            &service,
            &descriptor(0, 20),
            Instant::now() + Duration::from_secs(30),
            &AtomicBool::new(false),
        );

        assert_eq!(result.unwrap().response(), &expected);
        assert_eq!(script.requests(), 1);
        assert_eq!(script.timeouts(), [SEARCH_REQUEST_TIMEOUT]);
    }
}

#[test]
fn rate_limit_is_bounded_by_the_deadline() {
    let budget = Duration::from_secs(10);
    assert!(budget < RetryPolicy::catalog().rate_limit_floor());

    let script = Script::new(vec![status_reply(429)]);
    let service = SearchService::new(script.clone());
    let started = Instant::now();

    let result = search_with_recovery(
        &service,
        &descriptor(0, 20),
        started + budget,
        &AtomicBool::new(false),
    );

    assert_eq!(result.unwrap().response(), &SearchResponse::RateLimited);
    assert_eq!(script.requests(), 1);
    assert!(
        started.elapsed() < RetryPolicy::catalog().rate_limit_floor(),
        "the cooldown must not outlive the remaining budget"
    );
}

#[test]
fn deadline_elapsed_before_request() {
    let script = Script::new(Vec::new());
    let service = SearchService::new(script.clone());
    let deadline = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .expect("one second before now is representable");

    let result = search_with_recovery(
        &service,
        &descriptor(0, 20),
        deadline,
        &AtomicBool::new(false),
    );

    assert_eq!(result.unwrap_err(), SearchRecoveryError::DeadlineElapsed);
    assert_eq!(script.requests(), 0);
    assert!(script.timeouts().is_empty());
}

#[test]
fn cancellation_before_request() {
    let script = Script::new(Vec::new());
    let service = SearchService::new(script.clone());
    let cancelled = AtomicBool::new(true);

    let result = search_with_recovery(
        &service,
        &descriptor(0, 20),
        Instant::now() + Duration::from_secs(30),
        &cancelled,
    );

    assert_eq!(result.unwrap_err(), SearchRecoveryError::Cancelled);
    assert_eq!(script.requests(), 0);
}

#[test]
fn cancellation_during_cooldown_returns_promptly() {
    let cancelled = Arc::new(AtomicBool::new(false));
    let (served_tx, served_rx) = mpsc::channel();
    let (result_tx, result_rx) = mpsc::channel::<Result<SearchAttempt, SearchRecoveryError>>();

    let flag = Arc::clone(&cancelled);
    let worker = std::thread::spawn(move || {
        let script = Script::new(vec![status_reply(429)]).with_notifier(served_tx);
        let service = SearchService::new(script);
        let result = search_with_recovery(
            &service,
            &descriptor(0, 20),
            Instant::now() + Duration::from_secs(60),
            &flag,
        );
        result_tx.send(result).unwrap();
    });

    served_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("the scripted request did not run");
    // The worker is now inside the 30 s rate-limit cooldown, which it enters
    // only because the 60 s deadline exceeds the floor.
    let set_at = Instant::now();
    cancelled.store(true, Ordering::Release);

    let result = result_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("cancellation during the cooldown did not return promptly");
    assert_eq!(result.unwrap_err(), SearchRecoveryError::Cancelled);
    assert!(set_at.elapsed() < Duration::from_secs(2));
    worker.join().unwrap();
}

#[test]
fn matching_page_is_returned() {
    let script = Script::new(vec![Ok(SearchTransportResponse::new(
        200,
        page_body(40, 100, 142),
    ))]);
    let service = SearchService::new(script.clone());

    let result = search_with_recovery(
        &service,
        &descriptor(40, 100),
        Instant::now() + Duration::from_secs(30),
        &AtomicBool::new(false),
    );

    let SearchResponse::Page(page) = result.unwrap().into_response() else {
        panic!("expected a matching page");
    };
    assert_eq!(page.offset(), 40);
    assert_eq!(page.limit(), 100);
    assert_eq!(page.total_hits(), 142);
    assert_eq!(page.next_offset(), Some(41));
    assert_eq!(script.requests(), 1);
    assert_eq!(script.timeouts(), [SEARCH_REQUEST_TIMEOUT]);
}
