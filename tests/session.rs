mod common;

use std::collections::BTreeMap;

use async_trait::async_trait;
use larascraper::{Context, Runner, RunnerRequest, RunnerResult, Scraper, ScraperResponse, Session, Settings};
use laravel::http::client;
use laravel::testing::prelude::*;

use common::{TestScraper, create};

fn cookies(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn store_merges_per_host_with_last_wins() {
    let session = Session::new();

    session.store("shop.test", &cookies(&[("sid", "1"), ("lang", "en")]));
    session.store("shop.test", &cookies(&[("sid", "2")]));

    assert_eq!(
        session.cookies_for("shop.test"),
        cookies(&[("sid", "2"), ("lang", "en")])
    );
}

#[test]
fn cookies_are_isolated_between_hosts() {
    let session = Session::new();

    session.store("shop.test", &cookies(&[("sid", "shop")]));
    session.store("other.test", &cookies(&[("sid", "other")]));

    assert_eq!(session.cookies_for("shop.test"), cookies(&[("sid", "shop")]));
    assert_eq!(session.cookies_for("other.test"), cookies(&[("sid", "other")]));
    assert!(session.cookies_for("nowhere.test").is_empty());
}

#[test]
fn an_empty_store_is_a_noop_and_all_exposes_the_jar() {
    let session = Session::new();

    session.store("shop.test", &BTreeMap::new());

    assert!(session.all().is_empty());

    session.store("shop.test", &cookies(&[("a", "1")]));

    assert_eq!(
        session.all(),
        BTreeMap::from([("shop.test".to_owned(), cookies(&[("a", "1")]))])
    );
}

#[test]
fn a_clone_shares_the_jar() {
    let session = Session::new();
    let other = session.clone();

    other.store("shop.test", &cookies(&[("a", "1")]));

    assert_eq!(session.cookies_for("shop.test"), cookies(&[("a", "1")]));
}

#[laravel::test(app = create)]
async fn session_continuity_replays_a_cookie_on_the_next_request(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with(
        "shop.test/login",
        client::response()
            .header("set-cookie", "sid=abc123; Path=/")
            .body("<title>login</title>"),
    );

    let session = Session::new();

    TestScraper::with_session(session.clone())
        .run("https://shop.test/login")
        .await?;

    assert_eq!(session.cookies_for("shop.test"), cookies(&[("sid", "abc123")]));

    TestScraper::with_session(session.clone())
        .run("https://shop.test/account")
        .await?;

    http.assert_sent(|request| request.url().ends_with("/login") && request.header("cookie").is_none());
    http.assert_sent(|request| request.url().ends_with("/account") && request.header("cookie") == Some("sid=abc123"));

    Ok(())
}

#[laravel::test(app = create)]
async fn without_a_session_nothing_is_replayed(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with(
        "*",
        client::response()
            .header("set-cookie", "sid=abc123")
            .body("<title>x</title>"),
    );

    TestScraper::run("https://shop.test/login").await?;
    TestScraper::run("https://shop.test/account").await?;

    http.assert_not_sent(|request| request.header("cookie").is_some());

    Ok(())
}

#[laravel::test(app = create)]
async fn explicit_cookies_win_over_session_cookies(_app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Explicit;

    #[async_trait]
    impl Scraper for Explicit {
        type Input = String;
        type Output = String;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1)
        }

        async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape(&url).cookies([("sid", "explicit")]).run().await
        }
    }

    let http = client::fake();
    let session = Session::new();

    session.store("shop.test", &cookies(&[("sid", "from-jar"), ("lang", "en")]));

    Explicit::with_session(session).run("https://shop.test/").await?;

    http.assert_sent(|request| request.header("cookie") == Some("lang=en; sid=explicit"));

    Ok(())
}

#[laravel::test(app = create)]
async fn the_fetch_builder_session_setter_threads_the_jar(_app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Manual;

    #[async_trait]
    impl Scraper for Manual {
        type Input = (String, Session);
        type Output = String;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1)
        }

        async fn handle(
            &self,
            this: &Context,
            (url, session): (String, Session),
        ) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape(&url).session(session).run().await
        }
    }

    let http = client::fake().with(
        "shop.test/login",
        client::response().header("set-cookie", "sid=zzz").body("ok"),
    );
    let session = Session::new();

    Manual::run(("https://shop.test/login".to_owned(), session.clone())).await?;
    Manual::run(("https://shop.test/next".to_owned(), session.clone())).await?;

    http.assert_sent(|request| request.url().ends_with("/next") && request.header("cookie") == Some("sid=zzz"));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failed_response_does_not_clobber_the_session(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake()
        .with(
            "shop.test/login",
            client::response().header("set-cookie", "sid=good").body("ok"),
        )
        .with(
            "shop.test/expired",
            client::response()
                .status(500)
                .header("set-cookie", "sid=poisoned")
                .body("boom"),
        );

    let session = Session::new();

    TestScraper::with_session(session.clone())
        .run("https://shop.test/login")
        .await?;

    let failed = TestScraper::with_session(session.clone())
        .run("https://shop.test/expired")
        .await;

    assert!(failed.is_err());
    assert_eq!(session.cookies_for("shop.test"), cookies(&[("sid", "good")]));

    Ok(())
}

/// A runner that mirrors the browser driver's cookie stance without any I/O: it carries no cookies,
/// refuses explicit ones, and answers with a `Set-Cookie`.
struct NonCookieRunner;

#[async_trait]
impl Runner for NonCookieRunner {
    fn supports_cookies(&self) -> bool {
        false
    }

    fn validate(&self, request: &RunnerRequest) -> larascraper::Result<()> {
        if request.cookies.is_empty() {
            Ok(())
        } else {
            Err(larascraper::Error::logic(
                "Cookies are only supported by the \"http\" driver for now.",
            ))
        }
    }

    async fn run(&self, _request: &RunnerRequest) -> larascraper::Result<RunnerResult> {
        Ok(RunnerResult {
            success: true,
            status: 200,
            html: Some("<title>quiet</title>".to_owned()),
            cookies: cookies(&[("sid", "never-stored")]),
            ..RunnerResult::default()
        })
    }
}

#[laravel::test(app = create)]
async fn a_session_is_a_noop_on_a_driver_without_cookie_support(_app: Application) -> larascraper::Result<()> {
    let session = Session::new();

    session.store("shop.test", &cookies(&[("sid", "jar")]));

    // No error on the way in, because the jar is never merged into the outbound cookies, and nothing
    // accumulated on the way out.
    let result = TestScraper::with_session(session.clone())
        .with(|settings| settings.driver_runner("quiet", NonCookieRunner).driver("quiet"))
        .run("https://shop.test/")
        .await?;

    assert_eq!(result.data.as_deref(), Some("quiet"));
    assert_eq!(session.cookies_for("shop.test"), cookies(&[("sid", "jar")]));

    // Explicit cookies are still a loud error there.
    let error = TestScraper::with(|settings| {
        settings
            .driver_runner("quiet", NonCookieRunner)
            .driver("quiet")
            .cookies([("a", "b")])
    })
    .run("https://shop.test/")
    .await
    .expect_err("the driver cannot carry cookies");

    assert!(error.to_string().contains("only supported by the \"http\" driver"));

    Ok(())
}
