//! Shared failure taxonomy and bounded recovery policy for provider work.
//!
//! Provider work reports one [`Failure`] variant. The variants are deliberately
//! narrow: they carry no response text, URL or provider message, so a caller
//! cannot surface raw provider output to the player. [`decide`] is the single
//! place that turns a failure, the number of attempts already made and a
//! [`RetryPolicy`] into either one bounded wait or a terminal outcome.
//!
//! This module performs no I/O and owns no clock. The caller performs the wait,
//! checks cancellation before each attempt and supplies the attempt count.

use std::{error::Error, fmt, time::Duration};

/// A typed reason provider work stopped or should be retried.
///
/// The type intentionally contains no strings. Provider response bodies,
/// headers and messages never reach this vocabulary, so a caller that renders
/// a failure cannot accidentally echo untrusted provider text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    /// The machine is offline; no request was delivered.
    Offline,
    /// The request exceeded its deadline, including connect and body reads.
    Timeout,
    /// A connection was refused, reset or ended before a complete response.
    Transport,
    /// The provider asked the client to wait before another request.
    ///
    /// `retry_after` is the parsed `Retry-After` delay when the response
    /// carried a valid one. An absent or malformed value is `None`, and the
    /// policy floor applies.
    RateLimited {
        /// The parsed wait requested by the provider, if any.
        retry_after: Option<Duration>,
    },
    /// The provider returned a server error status.
    ServerError {
        /// The observed 5xx status code.
        status: u16,
    },
    /// The provider withdrew this exact version.
    ///
    /// Withdrawal is not deletion: verified local content stays installed and
    /// readable. A withdrawn version is never acquired again.
    Withdrawn,
    /// The provider does not offer this exact version.
    NotFound,
    /// Downloaded bytes failed size or digest verification.
    Integrity,
    /// The player cancelled the operation.
    Cancelled,
    /// Local storage could not complete the operation.
    Storage,
}

impl Failure {
    /// Whether this failure is final for the operation, regardless of policy.
    ///
    /// Withdrawal, a missing version, failed verification, cancellation and a
    /// local storage error are never resolved by repeating the request.
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Withdrawn | Self::NotFound | Self::Integrity | Self::Cancelled | Self::Storage
        )
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Offline => "the provider is unreachable while the machine is offline",
            Self::Timeout => "the provider request timed out",
            Self::Transport => "the provider connection did not complete",
            Self::RateLimited { .. } => "the provider asked the client to slow down",
            Self::ServerError { status } => match status {
                500 => "the provider reported an internal server error",
                501 => "the provider does not implement the request",
                502 => "the provider reported a bad gateway",
                503 => "the provider is temporarily unavailable",
                504 => "the provider reported a gateway timeout",
                _ => "the provider reported a server error",
            },
            Self::Withdrawn => "the provider withdrew this version",
            Self::NotFound => "the provider does not offer this version",
            Self::Integrity => "downloaded content failed verification",
            Self::Cancelled => "the operation was cancelled",
            Self::Storage => "local storage could not complete the operation",
        })
    }
}

impl Error for Failure {}

/// One bounded decision made from a failure and a policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Recovery {
    /// Make one more attempt after waiting `after`.
    Retry {
        /// The bounded wait before the next attempt.
        after: Duration,
    },
    /// Stop. The failure is final for this operation.
    Terminal,
}

impl Recovery {
    /// Whether this decision allows another attempt.
    pub const fn is_retry(self) -> bool {
        matches!(self, Self::Retry { .. })
    }

    /// The bounded wait before another attempt, if the decision allows one.
    pub const fn retry_after(self) -> Option<Duration> {
        match self {
            Self::Retry { after } => Some(after),
            Self::Terminal => None,
        }
    }
}

/// A bounded retry policy for one provider operation.
///
/// The catalog policy uses a 30 s floor for a rate-limited response, a 60 s
/// floor for other transient failures and a 120 s ceiling on any single wait.
/// The single-retry policy keeps the existing immediate retry for the shipped
/// Mojang paths until that behavior is reviewed separately.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RetryPolicy {
    max_attempts: u32,
    rate_limit_floor: Duration,
    backoff_floor: Duration,
    max_wait: Duration,
}

impl RetryPolicy {
    /// A policy with an explicit attempt budget and wait floors.
    ///
    /// `max_attempts` counts the first attempt. A value of zero is treated as
    /// one so a policy can never retry without an attempt. A wait above
    /// `max_wait` is not shortened: the operation stops instead of requesting
    /// again before the provider allows.
    pub const fn new(
        max_attempts: u32,
        rate_limit_floor: Duration,
        backoff_floor: Duration,
        max_wait: Duration,
    ) -> Self {
        Self {
            max_attempts: if max_attempts == 0 { 1 } else { max_attempts },
            rate_limit_floor,
            backoff_floor,
            max_wait,
        }
    }

    /// The catalog policy: three attempts, 30 s rate-limit floor, 60 s other
    /// transient floor and a 120 s ceiling on one wait.
    pub const fn catalog() -> Self {
        Self::new(
            3,
            Duration::from_secs(30),
            Duration::from_secs(60),
            Duration::from_secs(120),
        )
    }

    /// One immediate retry with no wait, matching the shipped Mojang paths.
    ///
    /// A provider `Retry-After` longer than zero exceeds this policy's ceiling,
    /// so the operation stops rather than retrying before the requested time.
    pub const fn single_retry() -> Self {
        Self::new(2, Duration::ZERO, Duration::ZERO, Duration::ZERO)
    }

    /// The total number of attempts the operation may make, including the first.
    pub const fn max_attempts(self) -> u32 {
        self.max_attempts
    }

    /// The minimum wait applied to a rate-limited response.
    pub const fn rate_limit_floor(self) -> Duration {
        self.rate_limit_floor
    }

    /// The minimum wait applied to other transient failures.
    pub const fn backoff_floor(self) -> Duration {
        self.backoff_floor
    }

    /// The longest single wait this policy allows.
    pub const fn max_wait(self) -> Duration {
        self.max_wait
    }
}

/// Decide whether one more attempt is allowed and how long to wait first.
///
/// `attempt` is the number of attempts already made; values below one are
/// treated as one so a caller cannot obtain an extra retry by omitting the
/// count. A terminal failure returns [`Recovery::Terminal`] even when the
/// attempt budget remains, and an exhausted budget returns `Terminal` without
/// consulting the failure.
///
/// For a rate-limited failure the provider's parsed `Retry-After` is honoured
/// if it is longer than the policy floor. A wait longer than the policy ceiling
/// is not truncated; the decision is terminal so no request is made early.
pub fn decide(failure: Failure, attempt: u32, policy: RetryPolicy) -> Recovery {
    let attempts_made = attempt.max(1);
    if attempts_made >= policy.max_attempts {
        return Recovery::Terminal;
    }

    let (floor, retry_after) = match failure {
        Failure::RateLimited { retry_after } => (policy.rate_limit_floor, retry_after),
        Failure::Offline | Failure::Timeout | Failure::Transport | Failure::ServerError { .. } => {
            (policy.backoff_floor, None)
        }
        Failure::Withdrawn
        | Failure::NotFound
        | Failure::Integrity
        | Failure::Cancelled
        | Failure::Storage => return Recovery::Terminal,
    };

    let wait = retry_after.unwrap_or(floor).max(floor);
    if wait > policy.max_wait {
        return Recovery::Terminal;
    }
    Recovery::Retry { after: wait }
}

#[cfg(test)]
mod tests;
