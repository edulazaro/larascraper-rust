mod common;

use async_trait::async_trait;
use larascraper::{Context, Error, Proxy, Scraper, ScraperResponse, Settings, Throttle, ThrottlePolicy};
use laravel::http::client;
use laravel::testing::prelude::*;
use laravel::time::ToSpan;
use serde_json::Value;
use tokio::time::Instant;

use common::{configure, fetch};

fn throttled() -> Application {
    configure()
        .with_config(|config, _| {
            let config = config.section_mut::<larascraper::LarascraperConfig>();

            config.throttle.insert(
                "cendoj.search".to_owned(),
                ThrottlePolicy {
                    interval: 10,
                    lock_base: 120,
                    lock_max: 3600,
                    max_wait: 0,
                },
            );
            config.throttle.insert(
                "impatient".to_owned(),
                ThrottlePolicy {
                    interval: 10,
                    lock_base: 120,
                    lock_max: 3600,
                    max_wait: 15,
                },
            );
        })
        .create()
}

#[laravel::test(app = throttled)]
async fn an_unconfigured_key_never_waits_and_never_touches_the_cache(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("nobody.asked");

    assert!(!throttle.configured());
    assert_eq!(throttle.pace().await?, 0);
    assert_eq!(throttle.pace().await?, 0);
    assert_eq!(throttle.state().await?.last, 0);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn the_first_request_goes_out_immediately_and_the_next_waits_the_interval(
    app: Application,
) -> larascraper::Result<()> {
    tokio::time::pause();
    app.freeze_time();

    let throttle = Throttle::new("cendoj.search");

    assert!(throttle.configured());

    let started = Instant::now();

    assert_eq!(throttle.pace().await?, 0);
    assert_eq!(started.elapsed().as_secs(), 0);

    assert_eq!(throttle.pace().await?, 10);
    assert_eq!(started.elapsed().as_secs(), 10);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn pacing_is_shared_between_instances_and_slots_are_reserved_apart(app: Application) -> larascraper::Result<()> {
    tokio::time::pause();
    app.freeze_time();

    // Three processes arriving at the same instant get three different slots, not one shared one.
    let waits = [
        Throttle::new("cendoj.search").pace().await?,
        Throttle::new("cendoj.search").pace().await?,
        Throttle::new("cendoj.search").pace().await?,
    ];

    assert_eq!(waits, [0, 10, 20]);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn time_passing_clears_the_wait(app: Application) -> larascraper::Result<()> {
    tokio::time::pause();
    app.freeze_time();

    let throttle = Throttle::new("cendoj.search");

    throttle.pace().await?;

    app.travel(10.seconds());

    assert_eq!(throttle.pace().await?, 0);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn a_slot_further_away_than_max_wait_is_refused_and_left_for_whoever_comes_next(
    app: Application,
) -> larascraper::Result<()> {
    tokio::time::pause();
    app.freeze_time();

    let throttle = Throttle::new("impatient");

    assert_eq!(throttle.pace().await?, 0);
    assert_eq!(throttle.pace().await?, 10);

    let refused = throttle.pace().await.expect_err("20 seconds is more than 15");

    match refused {
        Error::Throttled(error) => assert_eq!(error.seconds, 20),
        other => panic!("expected a throttled refusal, got {other}"),
    }

    // The refused request did not take the slot: the one after it still sees the same queue.
    let before = throttle.state().await?.last;

    assert!(throttle.pace().await.is_err());
    assert_eq!(throttle.state().await?.last, before);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn without_max_wait_it_waits_however_long_it_takes(app: Application) -> larascraper::Result<()> {
    tokio::time::pause();
    app.freeze_time();

    let throttle = Throttle::new("cendoj.search");
    let mut last = 0;

    for _ in 0..6 {
        last = throttle.pace().await?;
    }

    assert_eq!(last, 50);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn a_proxy_is_available_until_it_is_refused_and_frees_up_with_time(app: Application) -> larascraper::Result<()> {
    app.freeze_time();

    let throttle = Throttle::new("cendoj.search");

    assert!(throttle.available("203.0.113.10:8080").await?);
    assert_eq!(throttle.lock_out("203.0.113.10:8080").await?, 120);
    assert!(!throttle.available("203.0.113.10:8080").await?);
    assert_eq!(throttle.locked_out().await?, vec!["203.0.113.10:8080".to_owned()]);

    app.travel(119.seconds());
    assert!(!throttle.available("203.0.113.10:8080").await?);

    app.travel(1.second());
    assert!(throttle.available("203.0.113.10:8080").await?);
    assert!(throttle.locked_out().await?.is_empty());

    Ok(())
}

#[laravel::test(app = throttled)]
async fn lockouts_do_not_spill_onto_other_proxies_or_other_keys(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("cendoj.search");

    throttle.lock_out("203.0.113.10:8080").await?;

    assert!(throttle.available("203.0.113.11:8080").await?);
    assert!(Throttle::new("some.other.key").available("203.0.113.10:8080").await?);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn each_refusal_doubles_the_wait_up_to_the_ceiling(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("cendoj.search");
    let mut waits = Vec::new();

    for _ in 0..7 {
        waits.push(throttle.lock_out("direct").await?);
    }

    assert_eq!(waits, [120, 240, 480, 960, 1920, 3600, 3600]);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn success_clears_the_lockout_and_its_escalation(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("cendoj.search");

    throttle.lock_out("p:1").await?;
    throttle.lock_out("p:1").await?;
    throttle.succeeded("p:1").await?;

    assert!(throttle.available("p:1").await?);
    assert_eq!(throttle.lock_out("p:1").await?, 120);

    // A success on a healthy proxy changes nothing.
    let before = throttle.state().await?;

    throttle.succeeded("healthy:1").await?;

    assert_eq!(throttle.state().await?, before);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn the_direct_exit_is_locked_out_like_any_other(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("cendoj.search");

    throttle.lock_out(Throttle::DIRECT).await?;

    assert!(!throttle.available(Throttle::DIRECT).await?);
    assert_eq!(throttle.locked_out().await?, vec!["direct".to_owned()]);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn it_reports_how_long_until_a_proxy_frees_up(app: Application) -> larascraper::Result<()> {
    app.freeze_time();

    let throttle = Throttle::new("cendoj.search");

    throttle.lock_out("a:1").await?;
    throttle.lock_out("a:1").await?;
    throttle.lock_out("b:1").await?;

    assert_eq!(throttle.next_free_in(&["a:1", "b:1"]).await?, 120);
    // A healthy proxy means no wait at all.
    assert_eq!(throttle.next_free_in(&["a:1", "b:1", "c:1"]).await?, 0);
    assert_eq!(throttle.next_free_in::<&str>(&[]).await?, 0);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn forget_wipes_the_target_clean(app: Application) -> larascraper::Result<()> {
    tokio::time::pause();
    app.freeze_time();

    let throttle = Throttle::new("cendoj.search");

    throttle.pace().await?;
    throttle.lock_out("a:1").await?;
    throttle.forget().await?;

    assert!(throttle.state().await?.exits.is_empty());
    assert_eq!(throttle.state().await?.last, 0);
    assert_eq!(throttle.pace().await?, 0);

    Ok(())
}

#[laravel::test(app = throttled)]
async fn the_state_is_one_cache_entry_per_key(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("cendoj.search");

    throttle.lock_out("203.0.113.10:8080").await?;

    let stored: Option<Value> = laravel::cache::get("larascraper:throttle:cendoj.search").await?;
    let stored = stored.expect("one entry");

    assert_eq!(stored["203.0.113.10:8080"]["lock_time"], 120);
    assert!(stored["203.0.113.10:8080"]["lock_until"].as_i64().is_some());

    Ok(())
}

// The fetch chain.

fn pooled() -> Application {
    configure()
        .with_config(|config, _| {
            let config = config.section_mut::<larascraper::LarascraperConfig>();

            config.proxies = vec![Proxy::new("203.0.113.10:8080"), Proxy::new("203.0.113.11:8080")];
            config
                .throttle
                .insert("example.com".to_owned(), ThrottlePolicy::default());
        })
        .create()
}

fn empty_pool() -> Application {
    configure()
        .with_config(|config, _| {
            config
                .section_mut::<larascraper::LarascraperConfig>()
                .throttle
                .insert("example.com".to_owned(), ThrottlePolicy::default());
        })
        .create()
}

/// Reports the proxy the chain would pick, for the scraper's own settings.
#[derive(Default)]
struct Drawing;

#[async_trait]
impl Scraper for Drawing {
    type Input = String;
    type Output = Value;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
        let throttle = Throttle::new("example.com");
        let proxy = this.scrape(&url).resolve_proxy(Some(&throttle)).await?;

        Ok(this.ok(serde_json::json!({ "url": proxy.url, "user": proxy.user, "pass": proxy.pass })))
    }
}

async fn drawn() -> Value {
    Drawing::run("https://example.com")
        .await
        .expect("a draw")
        .data
        .expect("data")
}

#[laravel::test(app = pooled)]
async fn a_refused_proxy_is_left_out_of_the_draw(_app: Application) -> larascraper::Result<()> {
    Throttle::new("example.com").lock_out("203.0.113.10:8080").await?;

    for _ in 0..12 {
        assert_eq!(drawn().await["url"], "203.0.113.11:8080");
    }

    Ok(())
}

#[laravel::test(app = pooled)]
async fn the_whole_pool_comes_back_when_every_proxy_is_locked_out(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("example.com");

    throttle.lock_out("203.0.113.10:8080").await?;
    throttle.lock_out("203.0.113.11:8080").await?;

    let mut seen = std::collections::BTreeSet::new();

    for _ in 0..40 {
        seen.insert(drawn().await["url"].as_str().expect("an address").to_owned());
    }

    assert_eq!(seen.len(), 2);

    Ok(())
}

#[laravel::test(app = pooled)]
async fn every_configured_proxy_is_reachable_by_the_draw(_app: Application) {
    let mut seen = std::collections::BTreeSet::new();

    for _ in 0..60 {
        seen.insert(drawn().await["url"].as_str().expect("an address").to_owned());
    }

    assert_eq!(seen.len(), 2);
}

#[laravel::test(app = pooled)]
async fn an_explicit_proxy_wins_over_the_pool_and_ignores_the_lockout(_app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Explicit;

    #[async_trait]
    impl Scraper for Explicit {
        type Input = ();
        type Output = Value;

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<Value>> {
            let throttle = Throttle::new("example.com");
            let proxy = this
                .scrape("https://example.com")
                .proxy_with("198.51.100.1:3128", "me", "pw")
                .resolve_proxy(Some(&throttle))
                .await?;

            Ok(this.ok(serde_json::json!({ "url": proxy.url, "user": proxy.user, "pass": proxy.pass })))
        }
    }

    Throttle::new("example.com").lock_out("198.51.100.1:3128").await?;

    let proxy = Explicit::run(()).await?.data.expect("data");

    assert_eq!(
        proxy,
        serde_json::json!({ "url": "198.51.100.1:3128", "user": "me", "pass": "pw" })
    );

    Ok(())
}

fn authenticated_pool() -> Application {
    configure()
        .with_config(|config, _| {
            config.section_mut::<larascraper::LarascraperConfig>().proxies = vec![
                Proxy::new("http://user:p%3Aw@203.0.113.10:8080"),
                Proxy::new("203.0.113.11:8080").auth("other", "secret"),
            ];
        })
        .create()
}

#[laravel::test(app = authenticated_pool)]
async fn credentials_ride_along_with_the_chosen_exit(_app: Application) {
    let mut seen = std::collections::BTreeMap::new();

    for _ in 0..60 {
        let proxy = drawn().await;

        seen.insert(
            proxy["url"].as_str().expect("an address").to_owned(),
            (
                proxy["user"].as_str().expect("a user").to_owned(),
                proxy["pass"].as_str().expect("a pass").to_owned(),
            ),
        );
    }

    // Inline credentials are split out of the URL and decoded, the array spelling is kept as it is.
    assert_eq!(seen["http://203.0.113.10:8080"], ("user".to_owned(), "p:w".to_owned()));
    assert_eq!(seen["203.0.113.11:8080"], ("other".to_owned(), "secret".to_owned()));
}

#[laravel::test(app = empty_pool)]
async fn an_empty_pool_resolves_to_nothing(_app: Application) {
    assert_eq!(
        drawn().await,
        serde_json::json!({ "url": null, "user": null, "pass": null })
    );
}

#[laravel::test(app = pooled)]
async fn a_free_proxy_makes_a_403_worth_retrying(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with("*", client::sequence().push(403).push("<p>ok</p>"));

    let response = fetch("https://example.com/", |chain| chain.retry(3, 15)).await?;

    // Not a single second was waited: a refusal rotates the exit instead of pausing.
    assert_eq!(response.status, 200);
    http.assert_sent_count(2);

    // The refused address is locked out for the target, the other one is not.
    let locked = Throttle::new("example.com").locked_out().await?;

    assert_eq!(locked.len(), 1);

    Ok(())
}

#[laravel::test(app = pooled)]
async fn no_free_proxy_means_there_is_nothing_left_to_try(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("example.com");
    let http = client::fake().with("*", 403);

    throttle.lock_out("203.0.113.10:8080").await?;
    throttle.lock_out("203.0.113.11:8080").await?;

    // Every exit is out already, and the one the fetch picks is locked out again by the refusal.
    let _ = fetch("https://example.com/", |chain| chain.retry(3, 0))
        .await
        .expect_err("refused");

    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = empty_pool)]
async fn the_direct_exit_is_locked_out_when_there_is_no_pool(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with("*", 429);

    let _ = fetch("https://example.com/", |chain| chain.retry(1, 0))
        .await
        .expect_err("refused");

    assert_eq!(
        Throttle::new("example.com").locked_out().await?,
        vec!["direct".to_owned()]
    );

    Ok(())
}

#[laravel::test(app = pooled)]
async fn a_success_on_an_exit_forgets_its_lockout(_app: Application) -> larascraper::Result<()> {
    let throttle = Throttle::new("example.com");

    throttle.lock_out("203.0.113.10:8080").await?;
    throttle.lock_out("203.0.113.11:8080").await?;

    let _http = client::fake().with("*", "<p>ok</p>");

    fetch("https://example.com/", |chain| chain).await?;

    // Whichever exit worked is clean again.
    assert_eq!(throttle.locked_out().await?.len(), 1);

    Ok(())
}

#[laravel::test(app = pooled)]
async fn a_scrapers_key_reaches_the_fetch_and_scopes_the_lockout(_app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Keyed;

    #[async_trait]
    impl Scraper for Keyed {
        type Input = ();
        type Output = String;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1).throttle_key("shop.listing")
        }

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape("https://example.com/").run().await
        }
    }

    let _http = client::fake().with("*", 429);

    assert!(Keyed::run(()).await.is_err());

    // The lockout is under the scraper's key, not under the host.
    assert_eq!(Throttle::new("shop.listing").locked_out().await?.len(), 1);
    assert!(Throttle::new("example.com").locked_out().await?.is_empty());

    Ok(())
}

#[laravel::test(app = throttled)]
async fn a_throttled_fetch_waits_its_turn_and_a_busy_target_refuses(app: Application) -> larascraper::Result<()> {
    tokio::time::pause();
    app.freeze_time();

    #[derive(Default)]
    struct Patient;

    #[async_trait]
    impl Scraper for Patient {
        type Input = ();
        type Output = String;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1).throttle_key("impatient")
        }

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape("https://example.com/").run().await
        }
    }

    let http = client::fake();
    let started = Instant::now();

    Patient::run(()).await?;
    Patient::run(()).await?;

    assert_eq!(started.elapsed().as_secs(), 10);

    // The third turn is 20 seconds away and the key allows 15.
    let error = Patient::run(()).await.expect_err("too busy");

    assert!(matches!(error, Error::Throttled(_)));
    http.assert_sent_count(2);

    Ok(())
}
