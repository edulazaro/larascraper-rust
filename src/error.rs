use std::fmt;

use crate::support::RequestResponse;

/// A scrape-level (content) failure: a captcha wall, an empty result set, or any other condition
/// where the request succeeded but the page did not yield what the scraper needed.
///
/// The message is the scrape error code, such as `captcha`, `no_results` or `no_file`. Whether it is
/// returned from a crawler (caught by `Crawl::run`) or from a scraper's own `handle` (caught by
/// `Scraper::handle_to_response`), it is folded into a failed `ScraperResponse`, exactly like
/// `this.fail("code")`. It never reaches the caller of `run`; only a [`RequestException`] does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrapeException {
    message: String,
}

impl ScrapeException {
    /// A failure with `message` as its error code.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    /// The scrape error code.
    pub fn error(&self) -> &str {
        &self.message
    }
}

impl Default for ScrapeException {
    fn default() -> Self {
        Self::new("scrape_failed")
    }
}

impl fmt::Display for ScrapeException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ScrapeException {}

/// A request-level failure: the network was down, or an HTTP status the fetcher treats as failure
/// survived the bounded retry loop.
///
/// It carries the [`RequestResponse`] it was built from, so a caller can branch on
/// `error.response().status`.
#[derive(Debug, Clone)]
pub struct RequestException {
    response: Box<RequestResponse>,
    message: String,
}

impl RequestException {
    /// A failure for `response`. The message defaults to the response error, or its status.
    pub fn new(response: RequestResponse) -> Self {
        let message = response
            .error
            .clone()
            .filter(|error| !error.is_empty())
            .unwrap_or_else(|| format!("Request failed with status {}", response.status));

        Self {
            response: Box::new(response),
            message,
        }
    }

    /// A failure with a message of its own.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();

        self
    }

    /// The HTTP-layer response that triggered this failure.
    pub fn response(&self) -> &RequestResponse {
        &self.response
    }
}

impl fmt::Display for RequestException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RequestException {}

/// The request was not made because waiting its turn would have taken too long.
///
/// Thrown by `Throttle::pace` when the next free slot for a target is further away than the key's
/// `max_wait`, and never when `max_wait` is `0`. It is a refusal to ask, not an answer: turning it
/// into an empty result would report a queue as a fact about the site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThrottledException {
    /// Seconds until the target is free again.
    pub seconds: u64,
}

impl ThrottledException {
    /// A refusal that would have waited `seconds`.
    pub fn new(seconds: u64) -> Self {
        Self { seconds }
    }
}

impl fmt::Display for ThrottledException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Throttled: the target is busy for another {}s.", self.seconds)
    }
}

impl std::error::Error for ThrottledException {}

/// A misuse of the API that PHP reports with a `LogicException` or `InvalidArgumentException`:
/// an unknown driver, browser actions on the `http` driver, `filter()` on a document in parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicException(pub String);

impl fmt::Display for LogicException {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for LogicException {}

/// Everything a scrape can fail with.
#[derive(Debug)]
pub enum Error {
    /// A request-level failure, the only one `Scraper::run` returns for a bad response.
    Request(RequestException),
    /// A content-level failure, folded into a failed `ScraperResponse` before it reaches the caller.
    Scrape(ScrapeException),
    /// The target was too busy to be asked within `max_wait`.
    Throttled(ThrottledException),
    /// A misuse of the API.
    Logic(LogicException),
    /// Anything else: the cache, a process, a spawned task.
    Other(laravel::Error),
}

/// The result of a fallible scraping operation.
pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// A misuse of the API, with its explanation.
    pub fn logic(message: impl Into<String>) -> Self {
        Self::Logic(LogicException(message.into()))
    }

    /// The [`RequestException`], when this is one.
    pub fn as_request(&self) -> Option<&RequestException> {
        match self {
            Self::Request(error) => Some(error),
            _ => None,
        }
    }

    /// The [`ScrapeException`], when this is one.
    pub fn as_scrape(&self) -> Option<&ScrapeException> {
        match self {
            Self::Scrape(error) => Some(error),
            _ => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(error) => error.fmt(f),
            Self::Scrape(error) => error.fmt(f),
            Self::Throttled(error) => error.fmt(f),
            Self::Logic(error) => error.fmt(f),
            Self::Other(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Request(error) => Some(error),
            Self::Scrape(error) => Some(error),
            Self::Throttled(error) => Some(error),
            Self::Logic(error) => Some(error),
            Self::Other(_) => None,
        }
    }
}

impl From<RequestException> for Error {
    fn from(error: RequestException) -> Self {
        Self::Request(error)
    }
}

impl From<ScrapeException> for Error {
    fn from(error: ScrapeException) -> Self {
        Self::Scrape(error)
    }
}

impl From<ThrottledException> for Error {
    fn from(error: ThrottledException) -> Self {
        Self::Throttled(error)
    }
}

impl From<LogicException> for Error {
    fn from(error: LogicException) -> Self {
        Self::Logic(error)
    }
}

impl From<laravel::Error> for Error {
    fn from(error: laravel::Error) -> Self {
        Self::Other(error)
    }
}
