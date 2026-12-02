use std::marker::PhantomData;

use crate::dom::{Document, Input};
use crate::error::Result;
use crate::support::ClassTarget;

/// A crawler that has been given its input: `create` returns one, and `parse` runs it.
pub struct CrawlerRun<C: Crawler> {
    crawler: C,
    document: Document,
}

impl<C: Crawler> CrawlerRun<C> {
    /// Parse the input by delegating to the crawler's `handle`.
    ///
    /// Kept as an alias of `Crawler::run`, which is the preferred entry.
    ///
    /// # Errors
    ///
    /// Fails with whatever `handle` fails with, a `ScrapeException` included.
    pub fn parse(&self) -> Result<C::Output> {
        self.crawler.handle(&self.document)
    }
}

/// Parsing only: a crawler receives a document and extracts data, with no idea how it was fetched.
///
/// The input is generic: an HTML string, an XML string, an arbitrary text payload parsed by regex, or
/// an array of named parts when a single fetch yields more than one document. A crawler never knows
/// about the network, the driver, retries or cookies, so the same crawler is reused across scrapers,
/// against fixtures in tests, or against a document obtained any other way.
///
/// There are three ways to read the input, and `this`, the [`Document`], offers them all:
///
/// - `this.filter(selector)`: a CSS query over the HTML document.
/// - `this.filter_xml(selector)`: a CSS query over an XML document.
/// - `this.raw()`: the untouched input, to run a regex, `serde_json` or read the parts.
///
/// ```ignore
/// #[derive(Default)]
/// struct BikeCrawler;
///
/// impl Crawler for BikeCrawler {
///     type Output = serde_json::Value;
///
///     fn handle(&self, this: &Document) -> larascraper::Result<Self::Output> {
///         Ok(json!({
///             "title": this.filter("title").text(""),
///             "price": this.filter(".price").text(""),
///         }))
///     }
/// }
///
/// let data = BikeCrawler::run(html)?;
/// ```
///
/// When a crawler detects a content-level failure, such as a captcha page, no results or an unexpected
/// layout, it returns `Err(ScrapeException::new("no_results").into())`. The crawl terminal that drove
/// it turns that into a `ScraperResponse` with `success` off and the code as its error.
pub trait Crawler: Default + Sized {
    /// What the crawler extracts.
    type Output;

    /// Extract and return the data. Use `this.filter(..)`, `this.filter_xml(..)` and `this.raw()` to
    /// read the document.
    ///
    /// # Errors
    ///
    /// Return a `ScrapeException` to signal a content-level failure.
    fn handle(&self, this: &Document) -> Result<Self::Output>;

    /// The crawler as a target of `crawl()`: the `Class::class` of PHP.
    fn class() -> ClassTarget<Self> {
        ClassTarget(PhantomData)
    }

    /// Wrap the input ready to parse, so a standalone parse reads as `BikeCrawler::create(input).parse()`.
    fn create(input: impl Into<Input>) -> CrawlerRun<Self> {
        CrawlerRun {
            crawler: Self::default(),
            document: Document::new(input),
        }
    }

    /// The standard entry point: create a crawler for the input and parse it, consistent with
    /// `Scraper::run` and `Spider::run`.
    ///
    /// # Errors
    ///
    /// Fails with whatever `handle` fails with.
    fn run(input: impl Into<Input>) -> Result<Self::Output> {
        Self::create(input).parse()
    }
}
