use std::collections::BTreeMap;

use serde_json::Value;

use super::CapturedFile;

/// The scraper-layer result returned by `Scraper::run`.
///
/// It is intentionally minimal: the parsed `data` plus a `success` and `error` verdict at the scrape
/// (content) level. The HTTP facts live on `this.request()` during `handle`, and on the
/// [`RequestException`](crate::RequestException) when a request-level failure is returned.
#[derive(Debug, Clone, PartialEq)]
pub struct ScraperResponse<T = Value> {
    /// What the scrape produced, or `None` when it failed without data.
    pub data: Option<T>,
    /// Whether the scrape succeeded at the content level.
    pub success: bool,
    /// The scrape-level error code when it failed. It is never an HTTP status.
    pub error: Option<String>,
}

impl<T> ScraperResponse<T> {
    /// A successful response carrying `data`.
    pub fn new(data: T) -> Self {
        Self {
            data: Some(data),
            success: true,
            error: None,
        }
    }

    /// A successful response with no data.
    pub fn empty() -> Self {
        Self {
            data: None,
            success: true,
            error: None,
        }
    }

    /// A failed response with an error code.
    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            data: None,
            success: false,
            error: Some(error.into()),
        }
    }

    /// A failed response that keeps data alongside the failure.
    pub fn failed_with(error: impl Into<String>, data: T) -> Self {
        Self {
            data: Some(data),
            success: false,
            error: Some(error.into()),
        }
    }

    /// Change the data, keeping the verdict.
    pub fn map<U>(self, change: impl FnOnce(T) -> U) -> ScraperResponse<U> {
        ScraperResponse {
            data: self.data.map(change),
            success: self.success,
            error: self.error,
        }
    }
}

/// The HTTP-layer value object: the raw result of a single fetch.
///
/// It is the low level counterpart of [`ScraperResponse`]. Where that carries the parsed result,
/// this carries the wire facts: status, html, cookies and an optional captured binary. It is
/// reachable inside a scraper as `this.request()`, and is carried by
/// [`RequestException`](crate::RequestException).
#[derive(Debug, Clone, Default)]
pub struct RequestResponse {
    /// The HTTP status code, `0` when the transport never got a response.
    pub status: u16,
    /// The transport or error message when the request failed.
    pub error: Option<String>,
    /// The fetched HTML, empty on failure or for a binary capture.
    pub html: String,
    /// A captured file, such as a PDF.
    pub file: Option<CapturedFile>,
    /// The content type of the response.
    pub content_type: Option<String>,
    /// Response cookies as a name to value map.
    pub cookies: BTreeMap<String, String>,
    /// What the page did that a DOM cannot show: `xhr` (the calls it made and their status),
    /// `failed` (requests that never completed) and `errors` (exceptions its own JavaScript raised).
    pub diagnostics: BTreeMap<String, Vec<String>>,
}

impl RequestResponse {
    /// Whether the response carries a 2xx status code.
    pub fn successful(&self) -> bool {
        (200..300).contains(&self.status)
    }
}
