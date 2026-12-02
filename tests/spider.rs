mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use larascraper::{
    Context, Crawler, Document, ScrapeException, Scraper, ScraperResponse, Session, Settings, Spider, SpiderContext,
};
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use tokio::time::Instant;

use common::create;

#[derive(Default)]
struct NameCrawler;

impl Crawler for NameCrawler {
    type Output = String;

    fn handle(&self, this: &Document) -> larascraper::Result<String> {
        let name = this.filter("h1").text("");

        if name == "boom" {
            return Err(ScrapeException::new("exploded").into());
        }

        Ok(name)
    }
}

/// Fetches `shop.com/games/{id}`. The input is the id, not a URL.
#[derive(Default)]
struct GameScraper;

#[async_trait]
impl Scraper for GameScraper {
    type Input = u32;
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1).retry_delay(0)
    }

    async fn handle(&self, this: &Context, id: u32) -> larascraper::Result<ScraperResponse<String>> {
        this.scrape(&format!("https://shop.com/games/{id}"))
            .crawl(NameCrawler::class())
            .run()
            .await
    }
}

type Seen = (Option<String>, Option<String>);
type Collected = Arc<Mutex<Vec<(u32, Option<String>, bool, Option<String>)>>>;

async fn pool_ids(ids: Vec<u32>, concurrency: usize) -> Vec<(u32, Option<String>, bool, Option<String>)> {
    let collected: Collected = Arc::default();
    let context = context(concurrency, 0);
    let seen = collected.clone();

    context
        .pool(ids, GameScraper::class(), move |data, id, response| {
            let seen = seen.clone();

            async move {
                seen.lock()
                    .expect("lock")
                    .push((id, data, response.success, response.error));
            }
        })
        .await;

    let mut collected = collected.lock().expect("lock").clone();

    collected.sort_by_key(|entry| entry.0);

    collected
}

fn context(concurrency: usize, delay: u64) -> SpiderContext {
    SpiderContext::new(Session::new(), concurrency, delay)
}

#[laravel::test(app = create)]
async fn pool_runs_every_item_and_collects(_app: Application) {
    let _http = client::fake()
        .with("shop.com/games/1", "<h1>Zelda</h1>")
        .with("shop.com/games/2", "<h1>Mario</h1>")
        .with("shop.com/games/3", "<h1>Metroid</h1>");

    let collected = pool_ids(vec![1, 2, 3], 10).await;

    assert_eq!(
        collected,
        vec![
            (1, Some("Zelda".to_owned()), true, None),
            (2, Some("Mario".to_owned()), true, None),
            (3, Some("Metroid".to_owned()), true, None),
        ]
    );
}

#[laravel::test(app = create)]
async fn items_are_params_not_urls_and_the_scraper_builds_its_own_url(_app: Application) {
    let http = client::fake().with("*", "<h1>X</h1>");

    pool_ids(vec![7], 10).await;

    http.assert_sent(|request| request.url() == "https://shop.com/games/7");
}

#[derive(Default)]
struct SearchScraper;

#[async_trait]
impl Scraper for SearchScraper {
    type Input = (String, u32);
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(
        &self,
        this: &Context,
        (term, page): (String, u32),
    ) -> larascraper::Result<ScraperResponse<String>> {
        this.scrape(&format!("https://shop.com/search?q={term}&page={page}"))
            .run()
            .await
    }
}

#[laravel::test(app = create)]
async fn items_can_be_several_params(_app: Application) {
    let http = client::fake();

    context(10, 0)
        .pool(
            vec![("zelda".to_owned(), 1), ("mario".to_owned(), 2)],
            SearchScraper::class(),
            |_, _, _| async {},
        )
        .await;

    http.assert_sent(|request| request.url() == "https://shop.com/search?q=zelda&page=1");
    http.assert_sent(|request| request.url() == "https://shop.com/search?q=mario&page=2");
}

#[laravel::test(app = create)]
async fn a_configured_template_applies_to_every_pooled_run(_app: Application) {
    let http = client::fake().with("*", "<h1>X</h1>");

    context(10, 0)
        .pool(
            vec![1, 2],
            GameScraper::with(|settings| settings.headers([("X-Template", "yes")]).user_agent("Pool/1.0")),
            |_, _, _| async {},
        )
        .await;

    http.assert_sent_count(2);
    http.assert_not_sent(|request| {
        request.header("x-template") != Some("yes") || request.header("user-agent") != Some("Pool/1.0")
    });
}

#[laravel::test(app = create)]
async fn one_bad_item_does_not_abort_the_crawl(_app: Application) {
    let _http = client::fake()
        .with("shop.com/games/1", "<h1>Zelda</h1>")
        .with("shop.com/games/2", client::response().status(404))
        .with("shop.com/games/3", "<h1>boom</h1>")
        .with("shop.com/games/4", client::failed_connection())
        .with("shop.com/games/5", "<h1>Kirby</h1>");

    let collected = pool_ids(vec![1, 2, 3, 4, 5], 10).await;

    // A request failure and a scrape failure both arrive at the collector as failed responses.
    assert_eq!(collected[0], (1, Some("Zelda".to_owned()), true, None));
    assert_eq!(collected[1], (2, None, false, Some("HTTP 404".to_owned())));
    assert_eq!(collected[2], (3, None, false, Some("exploded".to_owned())));
    assert!(!collected[3].2);
    assert!(collected[3].3.is_some());
    assert_eq!(collected[4], (5, Some("Kirby".to_owned()), true, None));
}

#[derive(Default)]
struct PanickingScraper;

#[async_trait]
impl Scraper for PanickingScraper {
    type Input = u32;
    type Output = String;

    async fn handle(&self, _this: &Context, id: u32) -> larascraper::Result<ScraperResponse<String>> {
        assert_ne!(id, 2, "item two is cursed");

        Ok(ScraperResponse::new(format!("item {id}")))
    }
}

#[laravel::test(app = create)]
async fn a_panicking_run_is_isolated_too(_app: Application) {
    let seen: Arc<Mutex<BTreeMap<u32, Seen>>> = Arc::default();
    let collector = seen.clone();

    context(10, 0)
        .pool(vec![1, 2, 3], PanickingScraper::class(), move |data, id, response| {
            let collector = collector.clone();

            async move {
                collector.lock().expect("lock").insert(id, (data, response.error));
            }
        })
        .await;

    let seen = seen.lock().expect("lock");

    assert_eq!(seen[&1].0.as_deref(), Some("item 1"));
    assert_eq!(seen[&3].0.as_deref(), Some("item 3"));
    assert!(seen[&2].0.is_none());
    assert!(seen[&2].1.as_deref().unwrap_or_default().contains("panicked"));
}

#[derive(Default)]
struct SlowScraper;

#[async_trait]
impl Scraper for SlowScraper {
    type Input = u32;
    type Output = u32;

    async fn handle(&self, this: &Context, id: u32) -> larascraper::Result<ScraperResponse<u32>> {
        laravel::task::sleep(10.seconds()).await;

        Ok(this.ok(id))
    }
}

#[laravel::test(app = create)]
async fn pool_overlaps_items_in_one_wave(_app: Application) {
    tokio::time::pause();

    let started = Instant::now();

    context(10, 0)
        .pool(vec![1, 2, 3, 4, 5], SlowScraper::class(), |_, _, _| async {})
        .await;

    // Five items that take ten seconds each, in ten.
    assert_eq!(started.elapsed().as_secs(), 10);
}

#[laravel::test(app = create)]
async fn pool_respects_the_concurrency_limit(_app: Application) {
    tokio::time::pause();

    let started = Instant::now();

    context(2, 0)
        .pool(vec![1, 2, 3, 4, 5], SlowScraper::class(), |_, _, _| async {})
        .await;

    // Two at a time: three waves.
    assert_eq!(started.elapsed().as_secs(), 30);

    let started = Instant::now();

    context(10, 0)
        .pool_with(vec![1, 2, 3, 4], SlowScraper::class(), |_, _, _| async {}, 1)
        .await;

    assert_eq!(started.elapsed().as_secs(), 40);
}

#[laravel::test(app = create)]
async fn the_delay_pauses_between_waves_and_not_before_the_first(_app: Application) {
    tokio::time::pause();

    let started = Instant::now();

    context(2, 500)
        .pool(vec![1, 2, 3, 4, 5], SlowScraper::class(), |_, _, _| async {})
        .await;

    // Three waves of ten seconds, and two pauses of half a second.
    assert!(
        (31_000..31_050).contains(&started.elapsed().as_millis()),
        "{:?}",
        started.elapsed()
    );
}

#[laravel::test(app = create)]
async fn items_are_pulled_from_a_lazy_iterator(_app: Application) {
    let _http = client::fake().with("*", "<h1>X</h1>");
    let pulled = Arc::new(Mutex::new(0u32));
    let counter = pulled.clone();

    let items = (1..=u32::MAX)
        .take(7)
        .inspect(move |_| *counter.lock().expect("lock") += 1);

    let waves = Arc::new(Mutex::new(Vec::new()));
    let record = waves.clone();
    let counter = pulled.clone();

    context(3, 0)
        .pool(items, GameScraper::class(), move |_, _, _| {
            let record = record.clone();
            let counter = counter.clone();

            async move {
                record.lock().expect("lock").push(*counter.lock().expect("lock"));
            }
        })
        .await;

    // Three, then three more, then the last one: never the whole list up front.
    assert_eq!(waves.lock().expect("lock").as_slice(), [3, 3, 3, 6, 6, 6, 7]);
}

#[laravel::test(app = create)]
async fn pooled_requests_are_retried_on_a_transient_status(_app: Application) {
    let http = client::fake().with(
        "shop.com/games/1",
        client::sequence().push(503).push(503).push("<h1>Zelda</h1>"),
    );

    let collected = {
        let seen: Collected = Arc::default();
        let record = seen.clone();

        context(10, 0)
            .pool(
                vec![1],
                GameScraper::with(|settings| settings.tries(3).retry_delay(0)),
                move |data, id, response| {
                    let record = record.clone();

                    async move {
                        record
                            .lock()
                            .expect("lock")
                            .push((id, data, response.success, response.error));
                    }
                },
            )
            .await;

        seen.lock().expect("lock").clone()
    };

    assert_eq!(collected, vec![(1, Some("Zelda".to_owned()), true, None)]);
    http.assert_sent_count(3);
}

#[laravel::test(app = create)]
async fn pooled_requests_give_up_after_exhausting_retries_and_fail_fast_otherwise(_app: Application) {
    let http = client::fake()
        .with("shop.com/games/1", 503)
        .with("shop.com/games/2", 404);

    let seen: Collected = Arc::default();
    let record = seen.clone();

    context(10, 0)
        .pool(
            vec![1, 2],
            GameScraper::with(|settings| settings.tries(3).retry_delay(0)),
            move |data, id, response| {
                let record = record.clone();

                async move {
                    record
                        .lock()
                        .expect("lock")
                        .push((id, data, response.success, response.error));
                }
            },
        )
        .await;

    // Three attempts at the 503, one at the 404.
    http.assert_sent_count(4);
    assert!(seen.lock().expect("lock").iter().all(|entry| !entry.2));
}

/// Logs in, then pools pages that need the cookie.
#[derive(Default)]
struct LoginScraper;

#[async_trait]
impl Scraper for LoginScraper {
    type Input = ();
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
        this.scrape("https://shop.com/login").run().await
    }
}

#[derive(Default)]
struct AccountSpider;

#[async_trait]
impl Spider for AccountSpider {
    type Output = usize;

    fn concurrency(&self) -> usize {
        2
    }

    async fn handle(&self, this: &SpiderContext) -> larascraper::Result<usize> {
        LoginScraper::with_session(this.session().clone()).run(()).await?;

        let done = Arc::new(Mutex::new(0usize));
        let counter = done.clone();

        this.pool(vec![1, 2, 3], GameScraper::class(), move |_, _, response| {
            let counter = counter.clone();

            async move {
                if response.success {
                    *counter.lock().expect("lock") += 1;
                }
            }
        })
        .await;

        let count = *done.lock().expect("lock");

        Ok(count)
    }
}

#[laravel::test(app = create)]
async fn the_shared_session_cookie_rides_every_pooled_request(_app: Application) -> larascraper::Result<()> {
    let http = client::fake()
        .with(
            "shop.com/login",
            client::response()
                .header("set-cookie", "sid=spider-session")
                .body("welcome"),
        )
        .with("shop.com/games/*", "<h1>Secret</h1>");

    // `run` gives the spider a fresh session, the login scraper fills it, and the pool inherits it.
    assert_eq!(AccountSpider::run().await?, 3);

    http.assert_sent_count(4);
    http.assert_sent(|request| {
        request.url().contains("/games/1") && request.header("cookie") == Some("sid=spider-session")
    });
    http.assert_sent(|request| {
        request.url().contains("/games/2") && request.header("cookie") == Some("sid=spider-session")
    });
    http.assert_sent(|request| {
        request.url().contains("/games/3") && request.header("cookie") == Some("sid=spider-session")
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn two_runs_of_a_spider_do_not_share_cookies(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with(
        "shop.com/login",
        client::response().header("set-cookie", "sid=one").body("ok"),
    );

    AccountSpider::run().await?;

    let first_requests = http.sent().len();

    AccountSpider::run().await?;

    // The second login did not carry the first run's cookie.
    let sent = http.sent();

    assert!(
        sent[first_requests..first_requests + 1]
            .iter()
            .all(|request| request.header("cookie").is_none())
    );

    Ok(())
}

#[derive(Default)]
struct TwoStepScraper;

#[async_trait]
impl Scraper for TwoStepScraper {
    type Input = u32;
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, id: u32) -> larascraper::Result<ScraperResponse<String>> {
        let token = this
            .scrape(&format!("https://shop.com/token/{id}"))
            .run()
            .await?
            .data
            .unwrap_or_default();

        this.scrape(&format!("https://shop.com/detail/{id}?token={token}"))
            .crawl(NameCrawler::class())
            .run()
            .await
    }
}

#[laravel::test(app = create)]
async fn a_multi_step_scraper_performs_both_requests_per_item(_app: Application) {
    let http = client::fake()
        .with("shop.com/token/*", "tok")
        .with("shop.com/detail/*", "<h1>Detail</h1>");

    let seen: Collected = Arc::default();
    let record = seen.clone();

    context(10, 0)
        .pool(vec![1, 2], TwoStepScraper::class(), move |data, id, response| {
            let record = record.clone();

            async move {
                record
                    .lock()
                    .expect("lock")
                    .push((id, data, response.success, response.error));
            }
        })
        .await;

    http.assert_sent_count(4);
    http.assert_sent(|request| request.url() == "https://shop.com/detail/1?token=tok");
    http.assert_sent(|request| request.url() == "https://shop.com/detail/2?token=tok");
    assert!(seen.lock().expect("lock").iter().all(|entry| entry.2));
}

#[laravel::test(app = create)]
async fn a_plain_scraper_run_outside_a_pool_still_works(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with("*", "<h1>Alone</h1>");

    assert_eq!(GameScraper::run(1u32).await?.data.as_deref(), Some("Alone"));

    Ok(())
}
