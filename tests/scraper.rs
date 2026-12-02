mod common;

use async_trait::async_trait;
use larascraper::{
    Context, Crawler, Document, Error, RequestException, ScrapeException, Scraper, ScraperResponse, Session, Settings,
};
use laravel::http::client;
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use common::{PAGE, TestScraper, TitleCrawler, create};

#[laravel::test(app = create)]
async fn class_mode_crawl_returns_the_parsed_data_in_a_scraper_response(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with("example.com/*", PAGE);

    let result = TestScraper::run("https://example.com/page").await?;

    assert!(result.success);
    assert_eq!(result.error, None);
    assert_eq!(result.data.as_deref(), Some("Hello"));

    Ok(())
}

#[derive(Default)]
struct RawScraper;

#[async_trait]
impl Scraper for RawScraper {
    type Input = String;
    type Output = Value;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
        let html = this.scrape(&url).run().await?.data.unwrap_or_default();

        // A bare return of data, wrapped as a successful response.
        Ok(this.ok(json!({ "length": html.len() })))
    }
}

#[laravel::test(app = create)]
async fn a_returned_value_is_wrapped_as_data(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with("*", "12345");

    let result = RawScraper::run("https://example.com").await?;

    assert!(result.success);
    assert_eq!(result.data, Some(json!({ "length": 5 })));

    Ok(())
}

#[derive(Default)]
struct FailingScraper;

#[async_trait]
impl Scraper for FailingScraper {
    type Input = String;
    type Output = Value;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
        this.scrape(&url).run().await?;

        Ok(this.fail("no_text"))
    }
}

#[laravel::test(app = create)]
async fn fail_returns_a_failed_response(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake();

    let result = FailingScraper::run("https://example.com").await?;

    assert!(!result.success);
    assert_eq!(result.error.as_deref(), Some("no_text"));
    assert_eq!(result.data, None);

    Ok(())
}

#[derive(Default)]
struct ThrowingScraper;

#[async_trait]
impl Scraper for ThrowingScraper {
    type Input = ();
    type Output = Value;

    async fn handle(&self, _this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<Value>> {
        Err(ScrapeException::new("captcha").into())
    }
}

#[laravel::test(app = create)]
async fn a_scrape_exception_in_handle_becomes_a_failed_response(_app: Application) -> larascraper::Result<()> {
    let result = ThrowingScraper::run(()).await?;

    assert!(!result.success);
    assert_eq!(result.error.as_deref(), Some("captcha"));

    Ok(())
}

#[derive(Default)]
struct RejectingCrawler;

impl Crawler for RejectingCrawler {
    type Output = String;

    fn handle(&self, this: &Document) -> larascraper::Result<String> {
        if this.filter("h1.product-title").count() == 0 {
            return Err(ScrapeException::new("no_product").into());
        }

        Ok(this.filter("h1.product-title").text(""))
    }
}

#[derive(Default)]
struct ProductScraper;

#[async_trait]
impl Scraper for ProductScraper {
    type Input = String;
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
        this.scrape(&url).crawl(RejectingCrawler::class()).run().await
    }
}

#[laravel::test(app = create)]
async fn a_crawlers_scrape_exception_is_captured_into_the_response(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with("*", "<html><body><p>nothing</p></body></html>");

    let result = ProductScraper::run("https://example.com").await?;

    assert!(!result.success);
    assert_eq!(result.error.as_deref(), Some("no_product"));

    let _http = client::fake().with("*", "<h1 class=\"product-title\"> Road bike </h1>");

    let result = ProductScraper::run("https://example.com").await?;

    assert_eq!(result.data.as_deref(), Some("Road bike"));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failed_request_returns_a_request_exception_with_the_response(_app: Application) {
    let _http = client::fake().with("*", client::response().status(404).body("gone"));

    let error = TestScraper::run("https://example.com/missing")
        .await
        .expect_err("a 404 fails the request");

    let exception: &RequestException = error.as_request().expect("a request level failure");

    assert_eq!(exception.response().status, 404);
    assert_eq!(exception.to_string(), "HTTP 404");
}

#[derive(Default)]
struct ExposingScraper;

#[async_trait]
impl Scraper for ExposingScraper {
    type Input = String;
    type Output = Value;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
        assert!(this.request().is_none(), "nothing has been fetched yet");

        this.scrape(&url).run().await?;

        let request = this.request().expect("the fetch wrote the request");

        Ok(this.ok(json!({
            "status": request.status,
            "cookies": request.cookies,
            "content_type": request.content_type,
        })))
    }
}

#[laravel::test(app = create)]
async fn the_request_is_populated_with_wire_facts(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with(
        "*",
        client::response()
            .status(200)
            .header("content-type", "text/html; charset=utf-8")
            .header("set-cookie", "sid=abc; Path=/; HttpOnly")
            .body("ok"),
    );

    let result = ExposingScraper::run("https://example.com").await?;

    assert_eq!(
        result.data,
        Some(json!({ "status": 200, "cookies": { "sid": "abc" }, "content_type": "text/html; charset=utf-8" }))
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn with_overrides_the_settings_before_run(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with("*", client::response().status(503));

    // The scraper declares one try; `with` makes it three, with no delay between them.
    let outcome = TestScraper::with(|settings| settings.tries(3).retry_delay(0))
        .run("https://example.com")
        .await;

    assert!(outcome.is_err());
    http.assert_sent_count(3);

    Ok(())
}

#[derive(Default)]
struct CustomerScraper;

#[async_trait]
impl Scraper for CustomerScraper {
    type Input = (String, u32);
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http").tries(1)
    }

    async fn handle(&self, this: &Context, (url, page): (String, u32)) -> larascraper::Result<ScraperResponse<String>> {
        Ok(this.ok(this
            .scrape(&format!("{url}?page={page}"))
            .run()
            .await?
            .data
            .unwrap_or_default()))
    }
}

#[laravel::test(app = create)]
async fn run_maps_several_parameters_to_handle(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    CustomerScraper::run(("https://example.com/list".to_owned(), 3)).await?;

    http.assert_sent(|request| request.url() == "https://example.com/list?page=3");

    Ok(())
}

#[laravel::test(app = create)]
async fn an_unknown_driver_is_rejected(_app: Application) {
    #[derive(Default)]
    struct Odd;

    #[async_trait]
    impl Scraper for Odd {
        type Input = ();
        type Output = String;

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape("https://example.com").driver("carrier-pigeon").run().await
        }
    }

    let error = Odd::run(()).await.expect_err("the driver does not exist");

    assert!(matches!(error, Error::Logic(_)));
    assert!(
        error
            .to_string()
            .contains("Unknown scraper driver [carrier-pigeon]. Available drivers: browser, http.")
    );
}

#[laravel::test(app = create)]
async fn the_http_driver_fails_fast_with_browser_actions(_app: Application) {
    use larascraper::BuildsActions;

    #[derive(Default)]
    struct Clicker;

    #[async_trait]
    impl Scraper for Clicker {
        type Input = ();
        type Output = String;

        fn settings(&self) -> Settings {
            Settings::new().driver("http")
        }

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape("https://example.com").click("#go").run().await
        }
    }

    let http = client::fake();
    let error = Clicker::run(()).await.expect_err("a plain request cannot click");

    assert!(error.to_string().contains("does not support browser actions"));
    http.assert_nothing_sent();
}

#[laravel::test(app = create)]
async fn a_lone_capture_is_harmless_on_the_http_driver(_app: Application) -> larascraper::Result<()> {
    use larascraper::BuildsActions;

    #[derive(Default)]
    struct Grabber;

    #[async_trait]
    impl Scraper for Grabber {
        type Input = ();
        type Output = usize;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1)
        }

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<usize>> {
            let file = this.scrape("https://example.com/doc.pdf").capture().file().await?;

            Ok(this.ok(file.size()))
        }
    }

    let _http = client::fake().with(
        "*",
        client::response()
            .header("content-type", "application/pdf")
            .body("%PDF-1.4 body"),
    );

    assert_eq!(Grabber::run(()).await?.data, Some(13));

    Ok(())
}

#[laravel::test(app = create)]
async fn the_browser_driver_rejects_post(_app: Application) {
    #[derive(Default)]
    struct Poster;

    #[async_trait]
    impl Scraper for Poster {
        type Input = ();
        type Output = String;

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape("https://example.com")
                .driver("browser")
                .method("POST")
                .run()
                .await
        }
    }

    let error = Poster::run(()).await.expect_err("the browser only navigates");

    assert!(error.to_string().contains("only supports GET navigation"));
}

#[laravel::test(app = create)]
async fn two_terminal_reads_on_one_builder_share_a_single_fetch(app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Twice;

    #[async_trait]
    impl Scraper for Twice {
        type Input = ();
        type Output = Value;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1)
        }

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<Value>> {
            let mut crawl = this.scrape("https://example.com").crawl("h1");

            let first = crawl.text().await?;
            let all = crawl.texts().await?;

            Ok(this.ok(json!({ "first": first, "all": all })))
        }
    }

    let http = client::fake().with("*", PAGE);
    let result = Twice::run(()).await?;

    assert_eq!(result.data, Some(json!({ "first": "One", "all": ["One", "Two"] })));
    http.assert_sent_count(1);

    let _ = app;

    Ok(())
}

#[laravel::test(app = create)]
async fn selector_mode_returns_empty_results_without_failing(_app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Nothing;

    #[async_trait]
    impl Scraper for Nothing {
        type Input = ();
        type Output = Value;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1)
        }

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<Value>> {
            let mut crawl = this.scrape("https://example.com").crawl(".missing");

            Ok(this.ok(json!({ "text": crawl.text().await?, "texts": crawl.texts().await? })))
        }
    }

    let _http = client::fake().with("*", PAGE);

    assert_eq!(Nothing::run(()).await?.data, Some(json!({ "text": "", "texts": [] })));

    Ok(())
}

#[laravel::test(app = create)]
async fn a_bare_fetch_builder_run_returns_the_html_as_data(_app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Bare;

    #[async_trait]
    impl Scraper for Bare {
        type Input = String;
        type Output = String;

        fn settings(&self) -> Settings {
            Settings::new().driver("http").tries(1)
        }

        async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
            this.scrape(&url).run().await
        }
    }

    let _http = client::fake().with("*", "<p>raw</p>");

    assert_eq!(
        Bare::run("https://example.com").await?.data.as_deref(),
        Some("<p>raw</p>")
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn a_scraper_is_resolved_through_make(_app: Application) -> larascraper::Result<()> {
    #[derive(Default)]
    struct Configured {
        suffix: String,
    }

    #[async_trait]
    impl Scraper for Configured {
        type Input = ();
        type Output = String;

        fn make() -> Self {
            Self {
                suffix: "-made".to_owned(),
            }
        }

        async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
            Ok(this.ok(format!("scraper{}", self.suffix)))
        }
    }

    assert_eq!(Configured::run(()).await?.data.as_deref(), Some("scraper-made"));

    let session = Session::new();

    assert_eq!(
        Configured::with_session(session).run(()).await?.data.as_deref(),
        Some("scraper-made")
    );

    Ok(())
}

#[test]
fn the_default_settings_are_the_php_defaults() {
    let settings = Settings::default();

    assert_eq!(settings.driver, "browser");
    assert_eq!(settings.timeout, 20_000);
    assert_eq!(settings.tries, 3);
    assert_eq!(settings.retry_delay, 15);
    assert_eq!(settings.http_method, "GET");
    assert!(settings.user_agent.is_none());
    assert!(settings.proxy.is_none());

    let _ = TitleCrawler::class();
}
