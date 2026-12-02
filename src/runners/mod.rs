//! The drivers: what actually fetches a URL.

mod http;
mod puppeteer;

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde_json::Value;

use crate::error::Result;

pub use http::HttpRunner;
pub use puppeteer::PuppeteerRunner;

/// How a request body is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BodyFormat {
    /// `application/x-www-form-urlencoded`.
    #[default]
    Form,
    /// `application/json`.
    Json,
}

impl BodyFormat {
    /// `json` is JSON; anything else is a form, as in PHP.
    pub fn parse(format: &str) -> Self {
        if format == "json" { Self::Json } else { Self::Form }
    }
}

/// Everything a runner needs to fetch one URL once.
///
/// In PHP the runner is configured through fluent setters. Here the fetch chain builds one of these
/// per attempt and hands it over, so the proxy and its credentials of a retry replace those of the
/// previous attempt without the runner keeping any state.
#[derive(Debug, Clone, Default)]
pub struct RunnerRequest {
    /// The URL to fetch.
    pub url: String,
    /// The timeout in milliseconds.
    pub timeout: u64,
    /// The request headers, in the order they were set.
    pub headers: Vec<(String, String)>,
    /// The ordered browser actions, as the JSON the Node script reads.
    pub actions: Vec<Value>,
    /// The HTTP method, upper case.
    pub method: String,
    /// The request body for non-GET requests.
    pub body: Option<Value>,
    /// How the body is encoded.
    pub body_format: BodyFormat,
    /// The request cookies.
    pub cookies: BTreeMap<String, String>,
    /// The cookie domain, which defaults to the URL host.
    pub cookie_domain: Option<String>,
    /// The user agent to claim, or `None` to let the driver decide.
    pub user_agent: Option<String>,
    /// The proxy address, or empty.
    pub proxy: Option<String>,
    /// The proxy username, or the target's basic auth user when there is no proxy.
    pub user: Option<String>,
    /// The proxy password, or the target's basic auth password when there is no proxy.
    pub password: Option<String>,
}

/// What a runner reports about one fetch, the normalized array of the PHP runners.
#[derive(Debug, Clone, Default)]
pub struct RunnerResult {
    /// Whether the fetch succeeded.
    pub success: bool,
    /// The HTTP status, `0` if unknown.
    pub status: u16,
    /// The response body or the page HTML.
    pub html: Option<String>,
    /// The error message, or `None` on success.
    pub error: Option<String>,
    /// The captured binary.
    pub file: Option<Vec<u8>>,
    /// The response content type.
    pub content_type: Option<String>,
    /// Response cookies as a name to value map.
    pub cookies: BTreeMap<String, String>,
    /// What the page did that a DOM cannot show.
    pub diagnostics: BTreeMap<String, Vec<String>>,
}

impl RunnerResult {
    /// The result of a transport level failure: a refused connection, a DNS error, a timeout. The
    /// status is `0`.
    pub fn transport_failure(message: impl Into<String>) -> Self {
        Self {
            success: false,
            status: 0,
            html: None,
            error: Some(message.into()),
            ..Self::default()
        }
    }
}

/// A driver: fetches a URL and returns a normalized result, whatever the transport is, a headless
/// browser or a plain HTTP request.
///
/// Register one under a name with `Settings::driver_runner` and pick it with `driver("name")`.
#[async_trait]
pub trait Runner: Send + Sync {
    /// Whether this runner can carry outbound request cookies.
    ///
    /// A shared `Session` is only merged in and stored back on drivers that answer `true`; on one that
    /// cannot carry cookies the jar is a silent no-op instead of an error. Explicit cookies sent to
    /// such a driver are still a deliberate error.
    fn supports_cookies(&self) -> bool;

    /// Reject a request this driver cannot make, before anything is sent: browser actions on the
    /// `http` driver, a POST on the `browser` driver.
    ///
    /// # Errors
    ///
    /// Fails with a `Logic` error that explains the limitation.
    fn validate(&self, request: &RunnerRequest) -> Result<()>;

    /// Fetch the URL once.
    ///
    /// A failed request is a [`RunnerResult`] with `success` off. An error is for what keeps the
    /// driver from running at all, such as Node packages that are not installed; the fetch chain
    /// retries it like any other failure.
    ///
    /// # Errors
    ///
    /// Fails when the driver itself cannot run.
    async fn run(&self, request: &RunnerRequest) -> Result<RunnerResult>;
}
