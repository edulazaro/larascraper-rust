use std::collections::BTreeMap;
use std::sync::Arc;

use laravel::time::ToSpan;
use serde_json::Value;

use crate::actions::BuildsActions;
use crate::config::{Proxy, config};
use crate::error::{Error, RequestException, Result, ScrapeException};
use crate::runners::{BodyFormat, Runner, RunnerRequest, RunnerResult};
use crate::scraper::{Context, Settings};
use crate::support::{CapturedFile, Crawl, CrawlTarget, RequestResponse, ScraperResponse, Session, Throttle};

/// The per-request chain returned by `this.scrape(url)`.
///
/// It holds the per-request configuration (driver, timeout, headers, proxy, body, cookies) seeded
/// from the scraper's settings, plus the ordered browser actions built through [`BuildsActions`].
/// Its terminals perform the fetch and shape the result:
///
/// ```ignore
/// this.scrape(url).crawl(BikeCrawler::class()).run().await   // parse through a crawler
/// this.scrape(url).crawl(".card h3").texts().await            // inline CSS extraction
/// this.scrape(url).run().await                                // the raw html
/// this.scrape(url).capture().file().await                     // a captured binary
/// ```
///
/// `fetch` is the single place a request is performed: it runs the bounded retry loop, wraps the
/// runner result into a [`RequestResponse`], writes it to the scraper's `request`, memoizes it, and
/// fails with a [`RequestException`] on a request-level failure.
pub struct FetchBuilder {
    context: Context,
    url: String,
    driver: String,
    drivers: BTreeMap<String, Arc<dyn Runner>>,
    timeout: u64,
    headers: Vec<(String, String)>,
    user_agent: Option<String>,
    proxy: Option<String>,
    proxy_user: Option<String>,
    proxy_pass: Option<String>,
    max_retries: u32,
    retry_delay: u64,
    http_method: String,
    body: Option<Value>,
    body_format: BodyFormat,
    cookies: BTreeMap<String, String>,
    cookie_domain: Option<String>,
    session: Option<Session>,
    throttle_key: Option<String>,
    actions: Vec<Value>,
    fetched: Option<RequestResponse>,
    misconfigured: Option<String>,
}

impl BuildsActions for FetchBuilder {
    fn push_action(mut self, action: Value) -> Self {
        self.actions.push(action);

        self
    }

    fn get_actions(&self) -> &[Value] {
        &self.actions
    }
}

impl FetchBuilder {
    pub(crate) fn new(context: Context, url: impl Into<String>, settings: &Settings) -> Self {
        Self {
            session: context.session(),
            context,
            url: url.into(),
            driver: settings.driver.clone(),
            drivers: settings.drivers.clone(),
            timeout: settings.timeout,
            headers: settings.headers.clone(),
            user_agent: settings.user_agent.clone(),
            proxy: settings.proxy.clone(),
            proxy_user: settings.proxy_user.clone(),
            proxy_pass: settings.proxy_pass.clone(),
            max_retries: settings.tries,
            retry_delay: settings.retry_delay,
            http_method: settings.http_method.clone(),
            body: settings.body.clone(),
            body_format: settings.body_format,
            cookies: settings.cookies.clone(),
            cookie_domain: settings.cookie_domain.clone(),
            throttle_key: settings.throttle_key.clone(),
            actions: Vec::new(),
            fetched: None,
            misconfigured: None,
        }
    }

    /// Choose the runner driver: `browser` (Puppeteer) or `http` (plain HTTP), or one registered with
    /// `Settings::driver_runner`.
    ///
    /// An unknown driver is reported when the request is made, as an `InvalidArgumentException` is in
    /// PHP, so the chain stays fluent.
    #[must_use]
    pub fn driver(mut self, driver: &str) -> Self {
        if self.drivers.contains_key(driver) {
            self.driver = driver.to_owned();
        } else {
            let available = self.drivers.keys().cloned().collect::<Vec<_>>().join(", ");

            self.misconfigured = Some(format!(
                "Unknown scraper driver [{driver}]. Available drivers: {available}."
            ));
        }

        self
    }

    /// Set the timeout, in milliseconds.
    #[must_use]
    pub fn timeout(mut self, ms: u64) -> Self {
        self.timeout = ms;

        self
    }

    /// Set the request headers, replacing the ones the scraper declared.
    #[must_use]
    pub fn headers<K: Into<String>, V: Into<String>>(mut self, headers: impl IntoIterator<Item = (K, V)>) -> Self {
        self.headers = headers
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();

        self
    }

    /// Set the HTTP method. Only the `http` driver can use anything but `GET`.
    #[must_use]
    pub fn method(mut self, method: &str) -> Self {
        self.http_method = method.to_uppercase();

        self
    }

    /// Shortcut: `POST` with a body, sent as a form.
    #[must_use]
    pub fn post(self, body: impl Into<Value>) -> Self {
        self.post_with(body, "form")
    }

    /// Shortcut: `POST` with a body in the format given, `form` or `json`.
    #[must_use]
    pub fn post_with(mut self, body: impl Into<Value>, format: &str) -> Self {
        self.http_method = "POST".to_owned();
        self.body = Some(body.into());
        self.body_format = BodyFormat::parse(format);

        self
    }

    /// Set the request body.
    #[must_use]
    pub fn body(mut self, body: impl Into<Value>) -> Self {
        self.body = Some(body.into());

        self
    }

    /// Send the body as JSON.
    #[must_use]
    pub fn as_json(mut self) -> Self {
        self.body_format = BodyFormat::Json;

        self
    }

    /// Send the body as `x-www-form-urlencoded`.
    #[must_use]
    pub fn as_form(mut self) -> Self {
        self.body_format = BodyFormat::Form;

        self
    }

    /// Set the request cookies, name to value, for the host of the URL.
    #[must_use]
    pub fn cookies<K: Into<String>, V: Into<String>>(self, cookies: impl IntoIterator<Item = (K, V)>) -> Self {
        self.cookies_for(cookies, None)
    }

    /// Set the request cookies for a cookie domain: they are only sent to that host and its
    /// subdomains.
    #[must_use]
    pub fn cookies_for<'a, K: Into<String>, V: Into<String>>(
        mut self,
        cookies: impl IntoIterator<Item = (K, V)>,
        domain: impl Into<Option<&'a str>>,
    ) -> Self {
        self.cookies = cookies
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();
        self.cookie_domain = domain.into().map(str::to_owned);

        self
    }

    /// Thread a shared cookie jar through this request.
    ///
    /// On a driver that carries outbound cookies, the jar is merged into the request cookies before
    /// the fetch, under any explicit cookies, and receives `Set-Cookie` after a successful fetch, so
    /// a crawl keeps a single accumulating session. On a driver that cannot carry cookies, such as
    /// the browser, the jar is a documented no-op.
    #[must_use]
    pub fn session(mut self, session: Session) -> Self {
        self.session = Some(session);

        self
    }

    /// Set the proxy, `host:port` or a full URL.
    #[must_use]
    pub fn proxy(mut self, proxy: &str) -> Self {
        self.proxy = Some(proxy.to_owned());
        self.proxy_user = None;
        self.proxy_pass = None;

        self
    }

    /// Set the proxy with its credentials.
    #[must_use]
    pub fn proxy_with(mut self, proxy: &str, user: &str, pass: &str) -> Self {
        self.proxy = Some(proxy.to_owned());
        self.proxy_user = Some(user.to_owned());
        self.proxy_pass = Some(pass.to_owned());

        self
    }

    /// Claim a specific user agent for this fetch, or hand the question back to the driver with
    /// `None`.
    ///
    /// Rarely needed on the browser driver: left alone, it asks the Chrome it launches and only drops
    /// the word that gives headless away, so what it claims matches what it is. A string set here
    /// replaces the claim but not the browser, so anything it contradicts is a tell.
    #[must_use]
    pub fn user_agent<'a>(mut self, user_agent: impl Into<Option<&'a str>>) -> Self {
        self.user_agent = user_agent.into().map(str::to_owned);

        self
    }

    /// Set the attempts and the seconds to wait between them.
    #[must_use]
    pub fn retry(mut self, attempts: u32, seconds: u64) -> Self {
        self.max_retries = attempts;
        self.retry_delay = seconds;

        self
    }

    /// Terminal: fetch, then parse through a crawler class or extract inline.
    ///
    /// Pass `BikeCrawler::class()` and call `run()`, or a CSS selector and call `text()` or `texts()`.
    pub fn crawl<T: CrawlTarget>(self, target: T) -> Crawl<T> {
        Crawl::new(self, target)
    }

    /// Whether any configured proxy is free to try against this target. Asked right after a refusal,
    /// to decide whether retrying is worth anything: with every exit locked out there is nowhere left
    /// to go, and hammering the same address is exactly what earned the block.
    async fn has_healthy_proxy(&self, throttle: &Throttle) -> Result<bool> {
        for proxy in configured_proxies() {
            if throttle
                .available(proxy.url.as_deref().unwrap_or(Throttle::DIRECT))
                .await?
            {
                return Ok(true);
            }
        }

        Ok(false)
    }

    /// Decide which proxy this request goes through.
    ///
    /// An explicit `proxy()` always wins. Otherwise a random entry from the `proxies` configuration is
    /// used, so a site that blocks one address does not block every scrape. Given a throttle,
    /// addresses the target has recently refused are left out of the draw.
    pub async fn resolve_proxy(&self, throttle: Option<&Throttle>) -> Result<Proxy> {
        // Anything set explicitly wins, credentials included. They are meaningful on their own: the
        // http runner sends them as basic auth to the target site rather than to a proxy, so a scraper
        // may set a user and password with no address at all.
        if self.proxy.as_deref().is_some_and(|proxy| !proxy.is_empty())
            || self.proxy_user.is_some()
            || self.proxy_pass.is_some()
        {
            return Ok(Proxy {
                url: self.proxy.clone(),
                user: self.proxy_user.clone(),
                pass: self.proxy_pass.clone(),
            });
        }

        let mut proxies = configured_proxies();

        // Skip whatever the target has recently refused. Only when every proxy is locked out does the
        // pool fall back to the full list: a stale lockout is a better bet than not trying at all.
        if let Some(throttle) = throttle {
            let mut healthy = Vec::new();

            for proxy in &proxies {
                if throttle
                    .available(proxy.url.as_deref().unwrap_or(Throttle::DIRECT))
                    .await?
                {
                    healthy.push(proxy.clone());
                }
            }

            if !healthy.is_empty() {
                proxies = healthy;
            }
        }

        if proxies.is_empty() {
            return Ok(Proxy::default());
        }

        let draw = laravel::str::random(8).bytes().fold(0usize, |total, byte| {
            total.wrapping_mul(131).wrapping_add(usize::from(byte))
        });

        Ok(proxies[draw % proxies.len()].clone())
    }

    /// Accept both spellings of a configured proxy and return its parts.
    ///
    /// A string may carry credentials inline (`http://user:pass@host:port`); a [`Proxy`] with a user
    /// spells them out. Inline credentials are stripped from the URL rather than passed through:
    /// Chrome ignores them in `--proxy-server`, so the browser runner needs them separately.
    pub fn normalize_proxy(proxy: impl Into<Proxy>) -> Proxy {
        let proxy = proxy.into();

        if proxy.user.is_some() || proxy.pass.is_some() {
            return proxy;
        }

        let Some(url) = proxy.url.clone() else {
            return proxy;
        };

        let (scheme, rest) = match url.split_once("://") {
            Some((scheme, rest)) => (Some(scheme), rest),
            None => (None, url.as_str()),
        };

        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();

        // Unparseable, or nothing to strip: hand it over untouched.
        let Some((credentials, host)) = authority.rsplit_once('@') else {
            return proxy;
        };

        if credentials.is_empty() {
            return proxy;
        }

        let (user, pass) = match credentials.split_once(':') {
            Some((user, pass)) => (user, Some(pass)),
            None => (credentials, None),
        };

        // Rebuild the address without credentials, keeping the scheme only if it was there
        // (`host:port` must not become `http://host:port`).
        let address = match scheme {
            Some(scheme) => format!("{scheme}://{host}"),
            None => host.to_owned(),
        };

        Proxy {
            url: Some(address),
            user: Some(rawurldecode(user)),
            pass: pass.map(rawurldecode),
        }
    }

    /// Perform the fetch and return the HTTP-layer response.
    ///
    /// Idempotent: memoized on first success so the terminals can share one request. It runs the
    /// driver's runner with the bounded retry loop, wraps the result, writes it to the scraper's
    /// `request`, and fails with a [`RequestException`] when the request fails after the retries.
    ///
    /// # Errors
    ///
    /// Fails with a `Request` error on a request-level failure, with `Throttled` when the target is
    /// too busy, and with `Logic` when the chain asks the driver for something it cannot do.
    pub async fn fetch(&mut self) -> Result<&RequestResponse> {
        if self.fetched.is_none() {
            let response = self.fetch_blocking().await?;

            self.fetched = Some(response);
        }

        Ok(self.fetched.as_ref().expect("the fetch was just stored"))
    }

    async fn fetch_blocking(&self) -> Result<RequestResponse> {
        if let Some(message) = &self.misconfigured {
            return Err(Error::logic(message.clone()));
        }

        let host = host_of(&self.url);

        let runner = self
            .drivers
            .get(&self.driver)
            .cloned()
            .ok_or_else(|| Error::logic(format!("Unknown scraper driver [{}].", self.driver)))?;

        let mut cookies = self.cookies.clone();

        // A shared session only rides along on drivers that can carry outbound cookies; on one that
        // cannot, the jar is a documented no-op instead of an error. The jar's cookies for this host
        // go under any explicit cookies, which win, so an established session rides along without
        // clobbering an override.
        let session_active = self.session.is_some() && runner.supports_cookies();

        if session_active && let Some(session) = &self.session {
            let mut merged = session.cookies_for(&host);

            merged.extend(cookies);
            cookies = merged;
        }

        let mut request = RunnerRequest {
            url: self.url.clone(),
            timeout: self.timeout,
            headers: self.headers.clone(),
            actions: self.actions.clone(),
            method: self.http_method.clone(),
            body: self.body.clone(),
            body_format: self.body_format,
            cookies,
            cookie_domain: self.cookie_domain.clone(),
            user_agent: self.user_agent.clone(),
            ..RunnerRequest::default()
        };

        runner.validate(&request)?;

        let throttle = Throttle::new(self.throttle_key.clone().unwrap_or_else(|| host.clone()));

        let mut attempt = 0;
        let mut response = RunnerResult::default();
        let mut rotating;

        loop {
            attempt += 1;

            if attempt > self.max_retries {
                break;
            }

            // The exit is chosen per attempt, not once: a proxy the target has just refused is
            // skipped on the next try, which is the whole point of keeping more than one. The
            // credentials are replaced with it, so a retry through an open proxy does not carry the
            // previous one's.
            let proxy = self.resolve_proxy(Some(&throttle)).await?;
            let label = proxy.url.clone().unwrap_or_else(|| Throttle::DIRECT.to_owned());

            request.proxy = proxy.url.clone();
            request.user = proxy.user.clone();
            request.password = proxy.pass.clone();

            // Wait our turn against this target, however many processes are asking.
            throttle.pace().await?;

            tracing::info!("GETTING: {} (Attempt #{attempt})", self.url);

            match runner.run(&request).await {
                Ok(result) => {
                    response = result;

                    if response.success {
                        // This exit works: forget any lockout it was carrying.
                        throttle.succeeded(&label).await?;

                        break;
                    }

                    let status = response.status;

                    // The status alone is not the failure, it is a number the runner picked. A
                    // browser that cannot start, a missing Chrome, a connection the site closed
                    // without answering: all arrive here as 500, and the sentence that says which one
                    // lives in `error`.
                    let why = response.error.clone().unwrap_or_default();

                    tracing::warn!(
                        "Error getting {} on attempt #{attempt}: {status}{}",
                        self.url,
                        if why.trim().is_empty() {
                            String::new()
                        } else {
                            format!(" — {}", why.trim())
                        }
                    );

                    // A refusal is about the address, not the request: lock this exit out of this
                    // target for a while, longer each time, and let the next attempt go through
                    // another one.
                    let refused = matches!(status, 403 | 429);

                    if refused {
                        let seconds = throttle.lock_out(&label).await?;

                        tracing::warn!("Locked out {label} for {seconds}s after {status}");
                    }

                    // Waiting is for a target that might recover in a moment. A refusal is not that:
                    // the address is spent, and the next attempt goes out through a different one,
                    // which the pause does nothing to prepare. The target's own rhythm still applies:
                    // pace() runs either way.
                    rotating = refused;

                    // Only transient statuses get another attempt. A 403 joins them only when another
                    // exit is free to try: retrying it through the same address would just repeat the
                    // refusal.
                    let retriable = matches!(status, 408 | 429 | 500 | 502 | 503 | 504)
                        || (status == 403 && self.has_healthy_proxy(&throttle).await?);

                    if !retriable {
                        break;
                    }
                }
                Err(error) => {
                    tracing::warn!("Error getting {} on attempt #{attempt}: {error}", self.url);

                    rotating = false;

                    response = RunnerResult {
                        success: false,
                        status: response.status,
                        error: Some(error.to_string()),
                        html: Some(response.html.clone().unwrap_or_default()),
                        ..RunnerResult::default()
                    };
                }
            }

            if attempt < self.max_retries && !rotating {
                tracing::info!("Retrying in {} seconds...", self.retry_delay);

                if self.retry_delay > 0 {
                    laravel::task::sleep(i64::try_from(self.retry_delay).unwrap_or(i64::MAX).seconds()).await;
                }
            }
        }

        self.wrap_response(response, &host, session_active)
    }

    /// Turn a runner result into a [`RequestResponse`] and finish the fetch: write it to the
    /// scraper's `request`, fail on a request-level failure, and store the cookies back into the
    /// shared jar.
    fn wrap_response(&self, response: RunnerResult, host: &str, session_active: bool) -> Result<RequestResponse> {
        let file = response
            .file
            .as_ref()
            .map(|bytes| CapturedFile::new(bytes.clone(), response.content_type.clone()));

        let request = RequestResponse {
            status: response.status,
            error: response.error.clone(),
            html: response.html.clone().unwrap_or_default(),
            file,
            content_type: response.content_type.clone(),
            cookies: response.cookies.clone(),
            diagnostics: response.diagnostics.clone(),
        };

        // Make it reachable as `this.request()` inside the scraper.
        self.context.set_request(request.clone());

        if !response.success {
            return Err(RequestException::new(request).into());
        }

        // Accumulate Set-Cookie back into the shared jar so the next request in the crawl carries
        // them, but only on a successful fetch: cookies from a failed response, an error page or an
        // expired-session redirect, must never clobber the good session cookies later targets rely
        // on.
        if session_active && let Some(session) = &self.session {
            session.store(host, &request.cookies);
        }

        Ok(request)
    }

    /// Terminal: fetch and wrap the raw HTML into a [`ScraperResponse`].
    ///
    /// # Errors
    ///
    /// Fails as [`fetch`](Self::fetch) does.
    pub async fn run(mut self) -> Result<ScraperResponse<String>> {
        let request = self.fetch().await?;

        Ok(ScraperResponse::new(request.html.clone()))
    }

    /// Terminal: fetch and return the captured file.
    ///
    /// # Errors
    ///
    /// Fails with a [`ScrapeException`] of `no_file` when nothing was captured, and as
    /// [`fetch`](Self::fetch) does.
    pub async fn file(mut self) -> Result<CapturedFile> {
        let request = self.fetch().await?;

        request
            .file
            .clone()
            .ok_or_else(|| ScrapeException::new("no_file").into())
    }
}

fn configured_proxies() -> Vec<Proxy> {
    config()
        .proxies
        .into_iter()
        .filter(|proxy| proxy.url.as_deref().is_some_and(|url| !url.is_empty()) || proxy.user.is_some())
        .map(FetchBuilder::normalize_proxy)
        .collect()
}

pub(crate) fn host_of(url: &str) -> String {
    url.parse::<url::Url>()
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

/// PHP's `rawurldecode`: percent sequences are decoded, a `+` stays one.
fn rawurldecode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let pair = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or_default();

            if let Ok(byte) = u8::from_str_radix(pair, 16) {
                decoded.push(byte);
                index += 3;

                continue;
            }
        }

        decoded.push(bytes[index]);
        index += 1;
    }

    String::from_utf8_lossy(&decoded).into_owned()
}
