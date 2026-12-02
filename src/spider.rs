use std::future::Future;

use async_trait::async_trait;
use laravel::time::ToSpan;

use crate::error::Result;
use crate::scraper::{PendingScraper, Scraper};
use crate::support::{ScraperResponse, Session};

/// An imperative orchestrator for a multi-page crawl, with a concurrent `pool`.
///
/// Where a scraper handles one page, a spider walks a whole source. The developer writes the whole
/// orchestration inside `handle`: log in at the top, decide what to fetch, filter before pooling, and
/// fan the work out with `this.pool(..)`. A single shared [`Session`] is created by `run` and threaded
/// into every scraper the spider runs, so a login or CSRF cookie established up front rides into every
/// later request.
///
/// ```ignore
/// #[derive(Default)]
/// struct GamesSpider;
///
/// #[async_trait]
/// impl Spider for GamesSpider {
///     type Output = usize;
///
///     fn concurrency(&self) -> usize { 20 }
///     fn delay(&self) -> u64 { 250 }
///
///     async fn handle(&self, this: &SpiderContext) -> larascraper::Result<usize> {
///         LoginScraper::with_session(this.session().clone()).run(()).await?;
///
///         let ids = vec![1, 2, 3];
///
///         this.pool(ids.clone(), GameScraper::class(), |data, id, response| async move {
///             if response.success {
///                 // store `data` under `id`
///             }
///         })
///         .await;
///
///         Ok(ids.len())
///     }
/// }
///
/// let count = GamesSpider::run().await?;
/// ```
#[async_trait]
pub trait Spider: Default + Send + Sync + 'static {
    /// What `handle` reports back: a count, a summary.
    type Output: Send + 'static;

    /// The default number of scraper runs in flight per wave of `pool`.
    fn concurrency(&self) -> usize {
        10
    }

    /// The milliseconds to pause between waves of `pool`, to rate limit. `0` means no pause.
    fn delay(&self) -> u64 {
        0
    }

    /// The whole orchestration for this crawl: log in, decide the work, filter it, and fan it out
    /// with `pool`.
    async fn handle(&self, this: &SpiderContext) -> Result<Self::Output>;

    /// Create an instance. Override it for a spider that needs more than `Default`.
    fn make() -> Self {
        Self::default()
    }

    /// The entry point: make an instance, give it a fresh shared [`Session`], and run its `handle`.
    ///
    /// # Errors
    ///
    /// Fails with whatever `handle` fails with.
    async fn run() -> Result<Self::Output> {
        let spider = Self::make();
        let context = SpiderContext::new(Session::new(), spider.concurrency(), spider.delay());

        spider.handle(&context).await
    }
}

/// The running spider, `this` inside `handle`.
#[derive(Debug, Clone)]
pub struct SpiderContext {
    session: Session,
    concurrency: usize,
    delay: u64,
}

impl SpiderContext {
    /// A context to drive `pool` from outside a spider: with the jar to share, the concurrency of a
    /// wave and the milliseconds to pause between waves.
    pub fn new(session: Session, concurrency: usize, delay: u64) -> Self {
        Self {
            session,
            concurrency,
            delay,
        }
    }

    /// The shared cookie jar of this run, threaded into every scraper `pool` drives. Hand it to a
    /// login scraper up front: `LoginScraper::with_session(this.session().clone())`.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Run a scraper over each item concurrently, then hand each finished result to `collect`.
    ///
    /// Each item is the input of one scraper run, not a URL: the scraper builds its own URL from it
    /// inside `handle`. `scraper` is the scraper class, `GameScraper::class()`, or a configured one,
    /// `GameScraper::with(|s| s.driver("http").tries(5))`, used as the template of every run so its
    /// driver, proxy and settings apply to each item. A template is never shared between runs. The
    /// shared session is threaded into every run.
    ///
    /// `collect` is called once per item with `(data, item, response)`: the data, the item that
    /// produced it, and the verdict of the run, which is the response without its data, as the data is
    /// the first argument. Per-item errors are isolated: a request failure or any other error from a
    /// run is turned into a failed response, with no data, and still handed to `collect`, so one bad
    /// item never aborts the crawl. Check `response.success` inside it.
    ///
    /// Items are taken from the iterator lazily, one wave at a time, so an open-ended crawl never
    /// materializes the whole list. A wave is up to `concurrency` runs in flight; `delay` milliseconds
    /// pass between waves.
    pub async fn pool<S, I, F, Fut>(&self, items: I, scraper: PendingScraper<S>, collect: F)
    where
        S: Scraper,
        S::Input: Clone,
        I: IntoIterator<Item = S::Input>,
        F: FnMut(Option<S::Output>, S::Input, ScraperResponse<()>) -> Fut,
        Fut: Future<Output = ()>,
    {
        self.pool_with(items, scraper, collect, self.concurrency).await;
    }

    /// Like [`pool`](Self::pool), with a concurrency of its own.
    pub async fn pool_with<S, I, F, Fut>(
        &self,
        items: I,
        scraper: PendingScraper<S>,
        mut collect: F,
        concurrency: usize,
    ) where
        S: Scraper,
        S::Input: Clone,
        I: IntoIterator<Item = S::Input>,
        F: FnMut(Option<S::Output>, S::Input, ScraperResponse<()>) -> Fut,
        Fut: Future<Output = ()>,
    {
        let limit = concurrency.max(1);
        let mut items = items.into_iter();
        let mut first_wave = true;

        loop {
            let wave: Vec<S::Input> = items.by_ref().take(limit).collect();

            if wave.is_empty() {
                break;
            }

            // The rate limit throttles fresh waves, not the first one.
            if !first_wave && self.delay > 0 {
                laravel::task::sleep(i64::try_from(self.delay).unwrap_or(i64::MAX).milliseconds()).await;
            }

            first_wave = false;

            // Every item gets a scraper of its own, built from the template, with the shared jar.
            let runs: Vec<_> = wave
                .iter()
                .cloned()
                .map(|item| {
                    let run = scraper.fresh().use_session(self.session.clone());

                    laravel::task::spawn(async move { run.handle_to_response(item).await })
                })
                .collect();

            for (item, run) in wave.into_iter().zip(runs) {
                let response = match run.await {
                    Ok(Ok(response)) => response,
                    Ok(Err(error)) => ScraperResponse::failed(error.to_string()),
                    Err(error) => ScraperResponse::failed(format!("The scraper panicked: {error}")),
                };

                let ScraperResponse { data, success, error } = response;

                collect(
                    data,
                    item,
                    ScraperResponse {
                        data: None,
                        success,
                        error,
                    },
                )
                .await;
            }
        }
    }
}
