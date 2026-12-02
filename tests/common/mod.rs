#![allow(dead_code)]

use async_trait::async_trait;
use larascraper::{
    Context, Crawler, Document, LarascraperConfig, LarascraperServiceProvider, Scraper, ScraperResponse, Settings,
};
use laravel::foundation::ApplicationBuilder;
use laravel::testing::prelude::*;

/// The application the tests run in: the testing environment, an in-memory cache, and the provider.
pub fn configure() -> ApplicationBuilder {
    Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("CACHE_STORE", "memory")])
        .with_providers(|providers| {
            providers.add(LarascraperServiceProvider);
        })
}

pub fn create() -> Application {
    configure().create()
}

/// An application with this configuration applied on top of the defaults.
pub fn with_config(change: impl Fn(&mut LarascraperConfig) + Send + Sync + 'static) -> Application {
    configure()
        .with_config(move |config, _| change(config.section_mut::<LarascraperConfig>()))
        .create()
}

/// Pulls the `<title>` of a page.
#[derive(Default)]
pub struct TitleCrawler;

impl Crawler for TitleCrawler {
    type Output = String;

    fn handle(&self, this: &Document) -> larascraper::Result<String> {
        Ok(this.filter("title").text(""))
    }
}

/// The canonical happy path: the `http` driver, so `client::fake()` drives it, a single try so
/// failures surface without retries, and the `<title>` of the page.
#[derive(Default)]
pub struct TestScraper;

#[async_trait]
impl Scraper for TestScraper {
    type Input = String;
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
        this.scrape(&url).crawl(TitleCrawler::class()).run().await
    }
}

pub const PAGE: &str = "<html><head><title>Hello</title></head><body><h1>One</h1><h1>Two</h1></body></html>";

pub type Chain = Box<dyn FnOnce(larascraper::FetchBuilder) -> larascraper::FetchBuilder + Send>;

/// A scraper that fetches a URL through a chain the test builds, and returns the wire facts.
#[derive(Default)]
pub struct Chained;

#[async_trait]
impl Scraper for Chained {
    type Input = (String, Chain);
    type Output = larascraper::RequestResponse;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1).retry_delay(0)
    }

    async fn handle(
        &self,
        this: &Context,
        (url, chain): (String, Chain),
    ) -> larascraper::Result<ScraperResponse<larascraper::RequestResponse>> {
        let mut builder = chain(this.scrape(&url));

        builder.fetch().await?;

        Ok(this.ok(this.request().expect("the fetch wrote the request")))
    }
}

/// Fetch a URL through `chain`, with the `http` driver and a single try.
pub async fn fetch(
    url: &str,
    chain: impl FnOnce(larascraper::FetchBuilder) -> larascraper::FetchBuilder + Send + 'static,
) -> larascraper::Result<larascraper::RequestResponse> {
    Ok(Chained::run((url.to_owned(), Box::new(chain) as Chain))
        .await?
        .data
        .expect("a response"))
}
