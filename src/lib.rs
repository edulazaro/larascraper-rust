//! Larascraper for Laravel Rust: a scraper toolkit that splits fetching from parsing.
//!
//! A [`Scraper`] orchestrates the request, a [`Crawler`] turns the document into data, and a
//! [`Spider`] drives many of them concurrently over a whole source. Two drivers: a browser one built
//! on Puppeteer for pages that need JavaScript or interaction, and a plain HTTP one for everything
//! else.
//!
//! ```ignore
//! #[derive(Default)]
//! struct TitleScraper;
//!
//! #[async_trait]
//! impl Scraper for TitleScraper {
//!     type Input = String;
//!     type Output = Vec<String>;
//!
//!     fn settings(&self) -> Settings {
//!         Settings::new().driver("http")
//!     }
//!
//!     async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Vec<String>>> {
//!         Ok(ScraperResponse::new(this.scrape(&url).crawl("h1").texts().await?))
//!     }
//! }
//!
//! let titles = TitleScraper::run("https://example.com").await?.data;
//! ```
//!
//! It is the port of the PHP package [`edulazaro/larascraper`](https://github.com/edulazaro/larascraper)
//! to Laravel Rust 0.1 (beta), and its API follows the framework's changes until 1.0.

pub mod actions;
pub mod config;
pub mod console;
pub mod crawler;
pub mod dom;
pub mod error;
pub mod fetch;
pub mod provider;
pub mod runners;
pub mod scraper;
pub mod spider;
pub mod support;
pub mod xml;

pub use actions::{ActionBuilder, BuildsActions, CaptureOptions, SubmitOptions, WaitOptions};
pub use config::{LarascraperConfig, Proxy, ThrottlePolicy, config};
pub use crawler::{Crawler, CrawlerRun};
pub use dom::{Document, Input, Nodes};
pub use error::{Error, LogicException, RequestException, Result, ScrapeException, ThrottledException};
pub use fetch::FetchBuilder;
pub use provider::LarascraperServiceProvider;
pub use runners::{BodyFormat, HttpRunner, PuppeteerRunner, Runner, RunnerRequest, RunnerResult};
pub use scraper::{Context, PendingScraper, Scraper, Settings};
pub use spider::{Spider, SpiderContext};
pub use support::{CapturedFile, Condition, Crawl, RequestResponse, ScraperResponse, Session, Throttle};
