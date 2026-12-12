//! Opt-in recovery for catalog search background jobs. The caller owns provider
//! authorization, the operation deadline, and the cancellation flag.
use crate::{
    SearchAttempt, SearchDescriptor, SearchResponse, SearchService, SearchServiceError,
    SearchTransport, SEARCH_REQUEST_TIMEOUT,
};
use carbon_compat::failure::RetryPolicy;
use std::{
    error::Error,
    fmt,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchRecoveryError {
    Cancelled,
    DeadlineElapsed,
    Search(SearchServiceError),
}

impl fmt::Display for SearchRecoveryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("Catalog search was cancelled."),
            Self::DeadlineElapsed => f.write_str("Catalog search reached its deadline."),
            Self::Search(error) => error.fmt(f),
        }
    }
}
impl Error for SearchRecoveryError {}

/// Run on a background thread. A pending blocking GET can take up to its
/// bounded timeout to return. Cancellation during a cooldown is checked every
/// 100 milliseconds. Rate limiting ends the search after the cooldown; a
/// transient outage can trigger one fresh attempt.
pub fn search_with_recovery<T: SearchTransport>(
    service: &SearchService<T>,
    request: &SearchDescriptor,
    deadline: Instant,
    cancelled: &AtomicBool,
) -> Result<SearchAttempt, SearchRecoveryError> {
    run(
        service,
        request,
        deadline,
        cancelled,
        Instant::now,
        std::thread::sleep,
    )
}

fn run<T: SearchTransport>(
    service: &SearchService<T>,
    request: &SearchDescriptor,
    deadline: Instant,
    cancelled: &AtomicBool,
    now: impl Fn() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> Result<SearchAttempt, SearchRecoveryError> {
    let remaining = || {
        if cancelled.load(Ordering::Acquire) {
            return Err(SearchRecoveryError::Cancelled);
        }
        let budget = deadline.saturating_duration_since(now());
        if budget.is_zero() {
            return Err(SearchRecoveryError::DeadlineElapsed);
        }
        Ok(budget)
    };
    let policy = RetryPolicy::catalog();
    let mut retried = false;
    loop {
        let result = service
            .attempt_with_timeout(request, remaining()?.min(SEARCH_REQUEST_TIMEOUT))
            .map_err(SearchRecoveryError::Search);
        let budget = remaining()?;
        if retried {
            return result;
        }

        let (delay, retry) = match &result {
            Ok(attempt) => match attempt.response() {
                SearchResponse::RateLimited => (
                    policy
                        .rate_limit_floor()
                        .max(attempt.retry_after().unwrap_or_default()),
                    false,
                ),
                SearchResponse::ProviderUnavailable => (
                    policy
                        .backoff_floor()
                        .max(attempt.retry_after().unwrap_or_default()),
                    true,
                ),
                _ => return result,
            },
            Err(SearchRecoveryError::Search(SearchServiceError::Unavailable)) => {
                (policy.backoff_floor(), true)
            }
            Err(_) => return result,
        };
        if delay > policy.max_wait() || delay >= budget {
            return result;
        }
        let until = now() + delay;
        loop {
            let budget = remaining()?;
            let wait = until.saturating_duration_since(now());
            if wait.is_zero() {
                break;
            }
            sleep(wait.min(budget).min(Duration::from_millis(100)));
        }
        if !retry {
            return result;
        }
        retried = true;
    }
}

#[cfg(test)]
mod tests;
