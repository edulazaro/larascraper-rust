use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::fetch::FetchBuilder;
use crate::runners::{BodyFormat, HttpRunner, PuppeteerRunner, Runner};
use crate::support::{RequestResponse, ScraperResponse, Session};

/// What a scraper declares as properties in PHP: the strategy of its fetches.
///
/// A scraper returns it from [`Scraper::settings`], and every fetch chain it starts is seeded from it.
/// The names are the PHP property names in snake case, and the defaults are the PHP defaults.
#[derive(Clone)]
pub struct Settings {
    /// Which runner to use: `browser` (Puppeteer, the default) or `http`.
    pub driver: String,
    /// The runners available, by driver name.
    pub drivers: BTreeMap<String, Arc<dyn Runner>>,
    /// The request timeout, in milliseconds.
    pub timeout: u64,
    /// The request headers.
    pub headers: Vec<(String, String)>,
    /// The user agent to claim, or `None` to let the driver answer for itself.
    pub user_agent: Option<String>,
    /// The proxy server, `host:port` or a full URL.
    pub proxy: Option<String>,
    /// Groups this scraper's requests for pacing and proxy lockout. Scrapers sharing a key share a
    /// budget; `None` falls back to the host of the URL.
    pub throttle_key: Option<String>,
    /// The proxy username.
    pub proxy_user: Option<String>,
    /// The proxy password.
    pub proxy_pass: Option<String>,
    /// The maximum fetch attempts before giving up.
    pub tries: u32,
    /// The seconds to wait between retries.
    pub retry_delay: u64,
    /// The HTTP method of the `http` driver. The browser driver only navigates with `GET`.
    pub http_method: String,
    /// The request body for non-GET requests.
    pub body: Option<Value>,
    /// The body format: form or JSON.
    pub body_format: BodyFormat,
    /// The request cookies, name to value.
    pub cookies: BTreeMap<String, String>,
    /// The cookie domain, which defaults to the host of the URL.
    pub cookie_domain: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        let mut drivers: BTreeMap<String, Arc<dyn Runner>> = BTreeMap::new();

        drivers.insert("browser".to_owned(), Arc::new(PuppeteerRunner::new()));
        drivers.insert("http".to_owned(), Arc::new(HttpRunner));

        Self {
            driver: "browser".to_owned(),
            drivers,
            timeout: 20_000,
            headers: Vec::new(),
            user_agent: None,
            proxy: None,
            throttle_key: None,
            proxy_user: None,
            proxy_pass: None,
            tries: 3,
            retry_delay: 15,
            http_method: "GET".to_owned(),
            body: None,
            body_format: BodyFormat::Form,
            cookies: BTreeMap::new(),
            cookie_domain: None,
        }
    }
}

impl std::fmt::Debug for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Settings")
            .field("driver", &self.driver)
            .field("drivers", &self.drivers.keys().collect::<Vec<_>>())
            .field("timeout", &self.timeout)
            .field("headers", &self.headers)
            .field("user_agent", &self.user_agent)
            .field("proxy", &self.proxy)
            .field("throttle_key", &self.throttle_key)
            .field("tries", &self.tries)
            .field("retry_delay", &self.retry_delay)
            .field("http_method", &self.http_method)
            .finish_non_exhaustive()
    }
}

impl Settings {
    /// The defaults of a scraper that declares nothing.
    pub fn new() -> Self {
        Self::default()
    }

    /// The runner to use: `browser` or `http`, or a name registered with
    /// [`driver_runner`](Self::driver_runner).
    #[must_use]
    pub fn driver(mut self, driver: &str) -> Self {
        self.driver = driver.to_owned();

        self
    }

    /// Register a runner under a name, and pick it with `driver`.
    #[must_use]
    pub fn driver_runner(mut self, name: &str, runner: impl Runner + 'static) -> Self {
        self.drivers.insert(name.to_owned(), Arc::new(runner));

        self
    }

    /// The request timeout, in milliseconds.
    #[must_use]
    pub fn timeout(mut self, milliseconds: u64) -> Self {
        self.timeout = milliseconds;

        self
    }

    /// The request headers.
    #[must_use]
    pub fn headers<K: Into<String>, V: Into<String>>(mut self, headers: impl IntoIterator<Item = (K, V)>) -> Self {
        self.headers = headers
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();

        self
    }

    /// The user agent to claim.
    #[must_use]
    pub fn user_agent(mut self, user_agent: &str) -> Self {
        self.user_agent = Some(user_agent.to_owned());

        self
    }

    /// The proxy server.
    #[must_use]
    pub fn proxy(mut self, proxy: &str) -> Self {
        self.proxy = Some(proxy.to_owned());

        self
    }

    /// The throttle key.
    #[must_use]
    pub fn throttle_key(mut self, key: &str) -> Self {
        self.throttle_key = Some(key.to_owned());

        self
    }

    /// The proxy username.
    #[must_use]
    pub fn proxy_user(mut self, user: &str) -> Self {
        self.proxy_user = Some(user.to_owned());

        self
    }

    /// The proxy password.
    #[must_use]
    pub fn proxy_pass(mut self, pass: &str) -> Self {
        self.proxy_pass = Some(pass.to_owned());

        self
    }

    /// The maximum fetch attempts before giving up.
    #[must_use]
    pub fn tries(mut self, tries: u32) -> Self {
        self.tries = tries;

        self
    }

    /// The seconds to wait between retries.
    #[must_use]
    pub fn retry_delay(mut self, seconds: u64) -> Self {
        self.retry_delay = seconds;

        self
    }

    /// The HTTP method.
    #[must_use]
    pub fn http_method(mut self, method: &str) -> Self {
        self.http_method = method.to_uppercase();

        self
    }

    /// The request body.
    #[must_use]
    pub fn body(mut self, body: impl Into<Value>) -> Self {
        self.body = Some(body.into());

        self
    }

    /// The body format, `form` or `json`.
    #[must_use]
    pub fn body_format(mut self, format: &str) -> Self {
        self.body_format = BodyFormat::parse(format);

        self
    }

    /// The request cookies.
    #[must_use]
    pub fn cookies<K: Into<String>, V: Into<String>>(mut self, cookies: impl IntoIterator<Item = (K, V)>) -> Self {
        self.cookies = cookies
            .into_iter()
            .map(|(name, value)| (name.into(), value.into()))
            .collect();

        self
    }

    /// The cookie domain.
    #[must_use]
    pub fn cookie_domain(mut self, domain: &str) -> Self {
        self.cookie_domain = Some(domain.to_owned());

        self
    }
}

struct Run {
    settings: Settings,
    session: Option<Session>,
    request: Mutex<Option<RequestResponse>>,
}

/// The running scraper, `this` inside `handle`.
///
/// In PHP the scraper instance holds its configuration and the state of its run, and `handle` reads
/// both through `$this`. Here the instance is the declaration and this is the run: `this.scrape(url)`
/// is `$this->scrape($url)`, `this.request()` is `$this->request`, and `this.fail("code")` is
/// `$this->fail('code')`.
#[derive(Clone)]
pub struct Context {
    run: Arc<Run>,
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("settings", &self.run.settings)
            .finish_non_exhaustive()
    }
}

impl Context {
    pub(crate) fn new(settings: Settings, session: Option<Session>) -> Self {
        Self {
            run: Arc::new(Run {
                settings,
                session,
                request: Mutex::new(None),
            }),
        }
    }

    /// Start a per-request chain for the URL.
    ///
    /// The returned [`FetchBuilder`] carries the browser actions and the per-request configuration
    /// seeded from the scraper's settings, and exposes the terminals `crawl`, `run` and `file`.
    pub fn scrape(&self, url: &str) -> FetchBuilder {
        FetchBuilder::new(self.clone(), url, &self.run.settings)
    }

    /// The HTTP-layer response of the last fetch, `None` until the first fetch happens. It exposes
    /// the wire facts: status, html, cookies and an optional captured file.
    pub fn request(&self) -> Option<RequestResponse> {
        self.run.request.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    pub(crate) fn set_request(&self, request: RequestResponse) {
        *self.run.request.lock().unwrap_or_else(PoisonError::into_inner) = Some(request);
    }

    /// The cookie jar shared across a crawl, if the scraper was given one.
    pub fn session(&self) -> Option<Session> {
        self.run.session.clone()
    }

    /// The settings of this run.
    pub fn settings(&self) -> &Settings {
        &self.run.settings
    }

    /// Build a failed response from inside `handle`: `return Ok(this.fail("no_text"))`. It has the
    /// same effect as returning a `ScrapeException`, by return, so `handle` keeps a single exit style.
    pub fn fail<T>(&self, error: impl Into<String>) -> ScraperResponse<T> {
        ScraperResponse::failed(error)
    }

    /// Build a failed response that keeps data alongside the failure.
    pub fn fail_with<T>(&self, error: impl Into<String>, data: T) -> ScraperResponse<T> {
        ScraperResponse::failed_with(error, data)
    }

    /// Build a successful response explicitly: `Ok(this.ok(data))`.
    pub fn ok<T>(&self, data: T) -> ScraperResponse<T> {
        ScraperResponse::new(data)
    }
}

/// Base trait for scrapers.
///
/// A scraper is the orchestration layer. It does not hold the HTML, the crawler or the fetched file:
/// those belong to a per-request [`FetchBuilder`], created with `this.scrape(url)`, that carries the
/// browser actions and performs the fetch. What lives here is the strategy: how many retries, which
/// driver, proxy and headers, declared in [`settings`](Self::settings), which is where the PHP class
/// properties go.
///
/// ```ignore
/// #[derive(Default)]
/// struct BikeScraper;
///
/// #[async_trait]
/// impl Scraper for BikeScraper {
///     type Input = String;
///     type Output = Bike;
///
///     async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Bike>> {
///         this.scrape(&url).crawl(BikeCrawler::class()).run().await
///     }
/// }
///
/// let result = BikeScraper::run("https://shop.com/bikes/4").await?;
/// ```
///
/// `Input` is the parameters of `handle`, a tuple when there are several. `handle` returns a
/// [`ScraperResponse`]: a crawl terminal passes through, and `this.ok(data)` and `this.fail("code")`
/// build one. A `ScrapeException` returned from `handle` or from anything it calls is folded into a
/// failed response; request-level failures still reach the caller of `run`.
#[async_trait]
pub trait Scraper: Default + Send + Sync + 'static {
    /// The parameters of `handle`.
    type Input: Send + 'static;

    /// What a successful scrape produces.
    type Output: Send + 'static;

    /// The strategy of this scraper: the PHP class properties.
    fn settings(&self) -> Settings {
        Settings::default()
    }

    /// Fetch and parse. This is where the scraper does its work.
    async fn handle(&self, this: &Context, input: Self::Input) -> Result<ScraperResponse<Self::Output>>;

    /// Create an instance. Override it for a scraper that needs more than `Default`.
    fn make() -> Self {
        Self::default()
    }

    /// The scraper as a template, for `Spider::pool`: the `Class::class` of PHP.
    fn class() -> PendingScraper<Self> {
        PendingScraper::new(Self::make())
    }

    /// Run the scraper in one call: make an instance and invoke `handle`.
    ///
    /// A raw return value is wrapped as data, a [`ScraperResponse`] passes through, and a
    /// `ScrapeException` becomes a failed response.
    ///
    /// # Errors
    ///
    /// Fails with a `Request` error when a request fails after its retries.
    async fn run<I: Into<Self::Input> + Send>(input: I) -> Result<ScraperResponse<Self::Output>> {
        PendingScraper::new(Self::make()).handle_to_response(input).await
    }

    /// Configure a fresh instance, then hand it to a [`PendingScraper`] so the configuration survives
    /// to `run`. The closure receives the scraper's own settings: `with(|s| s.driver("http").tries(5))`.
    fn with(configure: impl FnOnce(Settings) -> Settings) -> PendingScraper<Self> {
        PendingScraper::new(Self::make()).with(configure)
    }

    /// Make the scraper session aware by injecting a shared cookie jar: the same jar is threaded into
    /// every fetch, so cookies established on one carry into the next.
    fn with_session(session: Session) -> PendingScraper<Self> {
        PendingScraper::new(Self::make()).use_session(session)
    }

    /// Hand this instance to a [`PendingScraper`] with a shared cookie jar.
    fn use_session(self, session: Session) -> PendingScraper<Self> {
        PendingScraper::new(self).use_session(session)
    }

    /// Invoke `handle` and normalize its outcome.
    ///
    /// # Errors
    ///
    /// Fails with a `Request` error when a request fails after its retries.
    async fn handle_to_response<I: Into<Self::Input> + Send>(&self, input: I) -> Result<ScraperResponse<Self::Output>> {
        execute(self, self.settings(), None, input.into()).await
    }
}

/// Run `handle` with the settings and session given, folding a `ScrapeException` into a failed
/// response.
async fn execute<S: Scraper>(
    scraper: &S,
    settings: Settings,
    session: Option<Session>,
    input: S::Input,
) -> Result<ScraperResponse<S::Output>> {
    let context = Context::new(settings, session);

    match scraper.handle(&context, input).await {
        Err(Error::Scrape(error)) => Ok(ScraperResponse::failed(error.error())),
        other => other,
    }
}

/// The wrapper returned by `Scraper::with`: a configured instance waiting for `run`.
///
/// In PHP it exists because one method name cannot be both static callable and keep instance state.
/// Here it carries the settings and the cookie jar to the run.
pub struct PendingScraper<S: Scraper> {
    scraper: S,
    settings: Settings,
    session: Option<Session>,
}

impl<S: Scraper> PendingScraper<S> {
    /// Wrap an instance, with the settings it declares.
    pub fn new(scraper: S) -> Self {
        let settings = scraper.settings();

        Self {
            scraper,
            settings,
            session: None,
        }
    }

    /// Change the settings: `with(|s| s.driver("http"))`.
    #[must_use]
    pub fn with(mut self, configure: impl FnOnce(Settings) -> Settings) -> Self {
        self.settings = configure(self.settings);

        self
    }

    /// Inject a shared cookie jar.
    #[must_use]
    pub fn use_session(mut self, session: Session) -> Self {
        self.session = Some(session);

        self
    }

    /// Run the wrapped, configured instance's `handle`.
    ///
    /// # Errors
    ///
    /// Fails with a `Request` error when a request fails after its retries.
    pub async fn run<I: Into<S::Input> + Send>(&self, input: I) -> Result<ScraperResponse<S::Output>> {
        self.handle_to_response(input).await
    }

    /// Run the wrapped, configured instance's `handle`.
    ///
    /// # Errors
    ///
    /// Fails with a `Request` error when a request fails after its retries.
    pub async fn handle_to_response<I: Into<S::Input> + Send>(&self, input: I) -> Result<ScraperResponse<S::Output>> {
        execute(&self.scraper, self.settings.clone(), self.session.clone(), input.into()).await
    }

    /// A fresh instance carrying the same configuration, with its own request state. A spider gives
    /// every item its own, so a template is never shared across concurrent runs.
    #[must_use]
    pub fn fresh(&self) -> Self {
        Self {
            scraper: S::make(),
            settings: self.settings.clone(),
            session: self.session.clone(),
        }
    }

    /// The settings the run will use.
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
}
