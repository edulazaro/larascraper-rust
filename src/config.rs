use std::collections::BTreeMap;

use laravel::config::Section;

/// Last-resort user agent of the `http` driver, used when the configuration has nothing usable to
/// say. It ages, which is why `http_user_agent` is where you change it.
pub const DEFAULT_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36";

/// A proxy of the pool, with the credentials apart from the address.
///
/// Credentials written inline in the URL (`http://user:secret@host:8080`) are split out before use,
/// so both spellings end up in the same place.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proxy {
    /// The address: `host:port`, or a full URL such as `socks5://host:1080`.
    pub url: Option<String>,
    /// The proxy username.
    pub user: Option<String>,
    /// The proxy password.
    pub pass: Option<String>,
}

impl Proxy {
    /// A proxy at `url`.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: Some(url.into()),
            user: None,
            pass: None,
        }
    }

    /// The same proxy with credentials, the array spelling of the PHP configuration.
    #[must_use]
    pub fn auth(mut self, user: impl Into<String>, pass: impl Into<String>) -> Self {
        self.user = Some(user.into());
        self.pass = Some(pass.into());

        self
    }
}

impl From<&str> for Proxy {
    fn from(url: &str) -> Self {
        Self::new(url)
    }
}

impl From<String> for Proxy {
    fn from(url: String) -> Self {
        Self::new(url)
    }
}

/// Pacing and lockout of one throttle key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThrottlePolicy {
    /// Seconds between requests, across all processes. `0` means no pacing.
    pub interval: u64,
    /// Seconds of the first lockout after a proxy is refused.
    pub lock_base: u64,
    /// Ceiling of the lockout; each further refusal doubles the wait up to it.
    pub lock_max: u64,
    /// Give up rather than hold a worker longer than this many seconds. `0` means no limit.
    pub max_wait: u64,
}

impl Default for ThrottlePolicy {
    fn default() -> Self {
        Self {
            interval: 0,
            lock_base: 120,
            lock_max: 3600,
            max_wait: 0,
        }
    }
}

impl ThrottlePolicy {
    /// A policy that only spaces requests `interval` seconds apart.
    pub fn every(interval: u64) -> Self {
        Self {
            interval,
            ..Self::default()
        }
    }
}

/// The package's configuration, the equivalent of `config/larascraper.php`.
///
/// Only `openai_key` reads the environment, through `OPENAI_API_KEY`. Everything else describes how
/// the application scrapes and is set in `src/app.rs` with `with_config`.
#[derive(Debug, Clone, Section)]
pub struct LarascraperConfig {
    /// Proxies available to every scrape that does not set one explicitly. With more than one, a
    /// random one is picked per request. An explicit `proxy()` always wins.
    pub proxies: Vec<Proxy>,

    /// Who the `http` driver says it is. An empty string claims nothing, which makes the HTTP client
    /// introduce itself with its own name. The `browser` driver ignores it and asks Chrome.
    #[section(default = DEFAULT_USER_AGENT.to_owned())]
    pub http_user_agent: String,

    /// Pacing and proxy lockout, per throttle key. Keys with no entry are not throttled at all and
    /// never touch the cache.
    pub throttle: BTreeMap<String, ThrottlePolicy>,

    /// The API key `vision("ai")` sends to an OpenAI compatible endpoint.
    #[env("OPENAI_API_KEY")]
    pub openai_key: Option<String>,

    /// The model `vision("ai")` asks.
    #[section(default = "gpt-4o-mini")]
    pub vision_model: String,

    /// The base URL of the chat completions endpoint `vision("ai")` calls.
    #[section(default = "https://api.openai.com/v1")]
    pub vision_base_url: String,

    /// The completion tokens `vision("ai")` allows per page.
    #[section(default = 2000)]
    pub vision_max_tokens: u64,

    /// Dots per inch the pages are rasterized at before OCR.
    #[section(default = 150)]
    pub vision_dpi: u64,

    /// The Tesseract language data to read with.
    #[section(default = "spa")]
    pub vision_lang: String,
}

/// The package's configuration, as the running application has it.
pub fn config() -> LarascraperConfig {
    laravel::config().section::<LarascraperConfig>().clone()
}
