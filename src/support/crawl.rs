use std::marker::PhantomData;

use crate::crawler::Crawler;
use crate::dom::Document;
use crate::error::{Error, Result};
use crate::fetch::FetchBuilder;
use crate::support::ScraperResponse;

/// What `crawl()` can be given: a selector for the inline terminals, or a crawler class.
pub trait CrawlTarget {}

impl CrawlTarget for &str {}
impl CrawlTarget for String {}
impl<C: Crawler> CrawlTarget for ClassTarget<C> {}

/// A crawler class as a target of `crawl()`: `BikeCrawler::class()`.
#[derive(Debug)]
pub struct ClassTarget<C>(pub PhantomData<fn() -> C>);

impl<C> Clone for ClassTarget<C> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<C> Copy for ClassTarget<C> {}

/// The terminal object returned by `FetchBuilder::crawl`.
///
/// It runs the shared fetch, so the request happens exactly once, and then shapes the result in one
/// of two modes decided by what `crawl` was given:
///
/// - **Crawler class mode**, `crawl(BikeCrawler::class())`: `run()` instantiates the crawler with the
///   fetched HTML, parses it, and returns a [`ScraperResponse`]. A `ScrapeException` the crawler
///   returns, a captcha or no results, is turned into a response with `success` off and the code as
///   its error. It does not bubble.
/// - **Selector mode**, `crawl(".price")`: `text()` and `texts()` extract inline.
///
/// PHP throws a `LogicException` when `run()` is called in selector mode. Here the two modes are two
/// types, so it does not compile.
pub struct Crawl<T> {
    builder: FetchBuilder,
    target: T,
}

impl<T: CrawlTarget> Crawl<T> {
    pub(crate) fn new(builder: FetchBuilder, target: T) -> Self {
        Self { builder, target }
    }
}

impl<C: Crawler> Crawl<ClassTarget<C>> {
    /// Fetch and parse through the crawler class, returning a [`ScraperResponse`].
    ///
    /// # Errors
    ///
    /// Fails when the request does. A `ScrapeException` from the crawler is part of the response, not
    /// an error.
    pub async fn run(mut self) -> Result<ScraperResponse<C::Output>> {
        let _ = &self.target;
        let html = self.builder.fetch().await?.html.clone();

        match C::run(html) {
            Ok(data) => Ok(ScraperResponse::new(data)),
            Err(Error::Scrape(error)) => Ok(ScraperResponse::failed(error.error())),
            Err(error) => Err(error),
        }
    }
}

impl<S: AsRef<str> + CrawlTarget> Crawl<S> {
    /// Fetch and return the text of the first element matching the selector, trimmed, or an empty
    /// string when nothing matched.
    ///
    /// # Errors
    ///
    /// Fails when the request does, or the selector is invalid.
    pub async fn text(&mut self) -> Result<String> {
        let html = self.builder.fetch().await?.html.clone();
        let matched = Document::new(html).try_filter(self.target.as_ref())?;

        Ok(if matched.is_empty() {
            String::new()
        } else {
            matched.first().text("")
        })
    }

    /// Fetch and return the text of every element matching the selector, or an empty list when
    /// nothing matched.
    ///
    /// # Errors
    ///
    /// Fails when the request does, or the selector is invalid.
    pub async fn texts(&mut self) -> Result<Vec<String>> {
        let html = self.builder.fetch().await?.html.clone();

        Ok(Document::new(html)
            .try_filter(self.target.as_ref())?
            .each(|node| node.text("")))
    }
}
