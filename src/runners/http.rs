use std::collections::BTreeMap;

use async_trait::async_trait;
use laravel::http::Method;
use laravel::http::client::{self, PendingRequest, Response, reqwest};
use laravel::time::ToSpan;
use serde_json::Value;

use super::{BodyFormat, Runner, RunnerRequest, RunnerResult};
use crate::config::{DEFAULT_USER_AGENT, config};
use crate::error::{Error, Result};
use crate::support::CapturedFile;

/// Fetch with a plain HTTP request, no browser.
///
/// A lightweight alternative to the Puppeteer runner: it fetches the URL with Laravel's HTTP client
/// instead of launching a headless Chromium. It is much faster and cheaper, but it cannot execute
/// browser actions or render JavaScript, so it only suits static pages and APIs.
#[derive(Debug, Clone, Copy, Default)]
pub struct HttpRunner;

impl HttpRunner {
    /// Last-resort user agent, used when the configuration has nothing usable to say.
    pub const DEFAULT_USER_AGENT: &'static str = DEFAULT_USER_AGENT;

    /// The proxy address with its credentials embedded, which is how HTTP clients authenticate
    /// against a proxy. Credentials are percent-encoded; the scheme, if any, is kept in front.
    pub fn proxy_url(proxy: &str, user: Option<&str>, pass: Option<&str>) -> String {
        let Some(user) = user.filter(|user| !user.is_empty()) else {
            return proxy.to_owned();
        };

        let mut auth = rawurlencode(user);

        if let Some(pass) = pass {
            auth.push(':');
            auth.push_str(&rawurlencode(pass));
        }

        auth.push('@');

        match proxy.split_once("://") {
            Some((scheme, rest)) if is_scheme(scheme) => format!("{scheme}://{auth}{rest}"),
            _ => format!("{auth}{proxy}"),
        }
    }

    /// Settle on a user agent: what the caller chose, else the configuration, else a browser.
    ///
    /// There is nobody to ask on this driver, so the default is written out. It is a browser rather
    /// than nothing because nothing is not silence: the HTTP client fills in its own name, and a
    /// scraping library whose out-of-the-box request announces itself as a script has a defect, not
    /// a neutral default.
    ///
    /// An empty configured value means claim nothing, and returns `None` so no header is added.
    pub fn resolve_user_agent(explicit: Option<&str>) -> Option<String> {
        if let Some(explicit) = explicit.filter(|agent| !agent.is_empty()) {
            return Some(explicit.to_owned());
        }

        let configured = config().http_user_agent;

        if configured.is_empty() { None } else { Some(configured) }
    }

    /// Normalize a settled response into the runner result.
    ///
    /// This is the single source of truth for turning a response into what `Scraper::run` consumes.
    /// A binary response, such as a PDF, a ZIP or an image, is exposed as a captured file so
    /// `this.request().file` works with the `http` driver. Text responses stay in `html`.
    pub fn normalize_response(response: &Response) -> RunnerResult {
        let content_type = response.header("content-type").map(str::to_owned);
        let body = response.bytes();
        let binary = looks_binary(content_type.as_deref(), body);
        let successful = response.successful();

        RunnerResult {
            success: successful,
            status: response.status().as_u16(),
            html: Some(if binary {
                String::new()
            } else {
                crate::dom::decode_html(body, content_type.as_deref())
            }),
            error: if successful {
                None
            } else {
                Some(format!("HTTP {}", response.status().as_u16()))
            },
            file: binary.then(|| body.to_vec()),
            content_type,
            cookies: parse_set_cookies(
                response
                    .headers()
                    .get_all("set-cookie")
                    .iter()
                    .filter_map(|value| value.to_str().ok()),
            ),
            diagnostics: BTreeMap::new(),
        }
    }

    /// Parse `Set-Cookie` header values into a name to value map: the first pair of each line, the
    /// attributes ignored.
    pub fn parse_set_cookies<'a>(lines: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, String> {
        parse_set_cookies(lines)
    }

    /// Whether the body of a response is a downloadable file rather than text.
    pub fn looks_binary(content_type: Option<&str>, body: &[u8]) -> bool {
        looks_binary(content_type, body)
    }

    /// Turn a captured result into the file the chain exposes.
    pub fn captured(result: &RunnerResult) -> Option<CapturedFile> {
        result
            .file
            .as_ref()
            .map(|bytes| CapturedFile::new(bytes.clone(), result.content_type.clone()))
    }

    fn build(request: &RunnerRequest) -> std::result::Result<PendingRequest, String> {
        let method = Method::from_bytes(request.method.to_uppercase().as_bytes())
            .map_err(|error| format!("Invalid HTTP method [{}]: {error}", request.method))?;

        let mut pending = client::request(method.clone(), request.url.clone());

        // An explicit header still outranks the user agent: writing one by hand is a deliberate act,
        // and this is only a default. The later header replaces the earlier of the same name.
        if let Some(agent) = Self::resolve_user_agent(request.user_agent.as_deref()) {
            pending = pending.header("user-agent", agent);
        }

        for (name, value) in &request.headers {
            pending = pending.header(name, value);
        }

        pending = pending.timeout(
            i64::try_from((request.timeout.div_ceil(1000)).max(1))
                .unwrap_or(i64::MAX)
                .seconds(),
        );

        // With a proxy, the credentials are the proxy's and travel in its URL; sending them as basic
        // auth would hand them to the target site and the proxy would answer 407. Without one, they
        // are the target's basic auth.
        if let Some(proxy) = request.proxy.as_deref().filter(|proxy| !proxy.is_empty()) {
            let address = Self::proxy_url(proxy, request.user.as_deref(), request.password.as_deref());
            let proxy = reqwest::Proxy::all(&address).map_err(|error| format!("Invalid proxy [{proxy}]: {error}"))?;

            pending = pending.configure_transport(move |transport| transport.proxy(proxy.clone()));
        } else if let (Some(user), Some(password)) = (
            request.user.as_deref().filter(|user| !user.is_empty()),
            request.password.as_deref(),
        ) {
            pending = pending.basic_auth(user, password);
        }

        if !request.cookies.is_empty() {
            let host = request
                .url
                .parse::<url::Url>()
                .ok()
                .and_then(|url| url.host_str().map(str::to_owned))
                .unwrap_or_default();
            let domain = request
                .cookie_domain
                .clone()
                .filter(|domain| !domain.is_empty())
                .unwrap_or_else(|| host.clone());

            if domain_matches(&host, &domain) {
                let cookies = request
                    .cookies
                    .iter()
                    .map(|(name, value)| format!("{name}={value}"))
                    .collect::<Vec<_>>()
                    .join("; ");

                pending = pending.header("cookie", cookies);
            }
        }

        if method != Method::GET {
            let payload = match &request.body {
                Some(body @ (Value::Object(_) | Value::Array(_))) => body.clone(),
                _ => Value::Object(serde_json::Map::new()),
            };

            pending = match request.body_format {
                BodyFormat::Json => pending.json(payload),
                BodyFormat::Form => pending.form(form_pairs(&payload)),
            };
        }

        Ok(pending)
    }
}

#[async_trait]
impl Runner for HttpRunner {
    fn supports_cookies(&self) -> bool {
        true
    }

    /// Genuine browser interactions are not supported here.
    ///
    /// The declarative `capture` action is the one exception: it does not drive the page, it only
    /// signals that a binary body is expected. The http runner already detects that on its own, so a
    /// lone `capture()` is a harmless no-op. Any real browser action (click, type, wait) still fails,
    /// because a plain HTTP request cannot perform it.
    fn validate(&self, request: &RunnerRequest) -> Result<()> {
        let browser_actions = request
            .actions
            .iter()
            .any(|action| action.get("type").and_then(Value::as_str) != Some("capture"));

        if browser_actions {
            return Err(Error::logic(
                "The \"http\" driver does not support browser actions (click, type, wait, etc.). \
                 Use the \"browser\" driver for pages that require interaction or JavaScript rendering.",
            ));
        }

        Ok(())
    }

    async fn run(&self, request: &RunnerRequest) -> Result<RunnerResult> {
        let pending = match Self::build(request) {
            Ok(pending) => pending,
            Err(message) => return Ok(RunnerResult::transport_failure(message)),
        };

        Ok(match pending.await {
            Ok(response) => Self::normalize_response(&response),
            Err(error) => RunnerResult::transport_failure(error.to_string()),
        })
    }
}

fn is_scheme(scheme: &str) -> bool {
    let mut characters = scheme.chars();

    characters.next().is_some_and(|first| first.is_ascii_alphabetic())
        && characters.all(|character| character.is_ascii_alphanumeric() || matches!(character, '+' | '.' | '-'))
}

/// PHP's `rawurlencode`: everything but `A-Za-z0-9-_.~` is percent-encoded.
pub(crate) fn rawurlencode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());

    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }

    encoded
}

/// The cookie jar rule: a cookie of `domain` goes to that host and its subdomains.
fn domain_matches(host: &str, domain: &str) -> bool {
    let domain = domain.trim_start_matches('.').to_lowercase();
    let host = host.to_lowercase();

    host == domain || host.ends_with(&format!(".{domain}"))
}

/// Flatten a value the way `http_build_query` does: `a[b]=c`, lists by index, `null` skipped.
fn form_pairs(value: &Value) -> Vec<(String, String)> {
    fn walk(prefix: Option<&str>, value: &Value, pairs: &mut Vec<(String, String)>) {
        let name = |key: &str| match prefix {
            Some(prefix) => format!("{prefix}[{key}]"),
            None => key.to_owned(),
        };

        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    walk(Some(&name(key)), value, pairs);
                }
            }
            Value::Array(items) => {
                for (index, value) in items.iter().enumerate() {
                    walk(Some(&name(&index.to_string())), value, pairs);
                }
            }
            Value::Null => {}
            Value::Bool(flag) => pairs.push((
                prefix.unwrap_or_default().to_owned(),
                if *flag { "1" } else { "0" }.to_owned(),
            )),
            Value::Number(number) => pairs.push((prefix.unwrap_or_default().to_owned(), number.to_string())),
            Value::String(text) => pairs.push((prefix.unwrap_or_default().to_owned(), text.clone())),
        }
    }

    let mut pairs = Vec::new();

    walk(None, value, &mut pairs);

    pairs
}

/// Decide whether a response body is a downloadable file, returned as a file, rather than text.
///
/// Textual types (`text/*`, JSON, XML, SVG) stay text. Known file families (PDF, archives, office
/// documents, images, audio, video, fonts) become a file. When the type is missing, a few magic
/// numbers are sniffed.
fn looks_binary(content_type: Option<&str>, body: &[u8]) -> bool {
    let kind = content_type
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase();

    if !kind.is_empty() {
        if kind.starts_with("text/") {
            return false;
        }

        const TEXTUAL: [&str; 8] = [
            "application/json",
            "application/xml",
            "application/xhtml+xml",
            "application/javascript",
            "application/ld+json",
            "application/rss+xml",
            "application/atom+xml",
            "image/svg+xml",
        ];

        if TEXTUAL.contains(&kind.as_str()) {
            return false;
        }

        return ["application/", "image/", "audio/", "video/", "font/"]
            .iter()
            .any(|family| kind.starts_with(family));
    }

    const SIGNATURES: [&[u8]; 6] = [
        b"%PDF",
        b"PK\x03\x04",
        b"\x89PNG\r\n",
        b"GIF8",
        b"\xFF\xD8\xFF",
        b"%!PS",
    ];

    SIGNATURES.iter().any(|signature| body.starts_with(signature))
}

/// Parse `Set-Cookie` header values into a name to value map: the first pair of each line, the
/// attributes ignored.
fn parse_set_cookies<'a>(lines: impl IntoIterator<Item = &'a str>) -> BTreeMap<String, String> {
    let mut cookies = BTreeMap::new();

    for line in lines {
        let pair = line.trim_start().split(';').next().unwrap_or_default();

        if let Some((name, value)) = pair.split_once('=') {
            let name = name.trim();

            if !name.is_empty() && !name.contains(char::is_whitespace) {
                cookies.insert(name.to_owned(), value.to_owned());
            }
        }
    }

    cookies
}
