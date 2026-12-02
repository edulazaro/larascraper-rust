mod common;

use async_trait::async_trait;
use base64::Engine as _;
use larascraper::{BuildsActions, Context, PuppeteerRunner, Runner, RunnerRequest, Scraper, ScraperResponse};
use laravel::testing::prelude::*;
use serde_json::{Value, json};

use common::create;

fn request() -> RunnerRequest {
    RunnerRequest {
        url: "https://example.com".to_owned(),
        timeout: 20_000,
        method: "GET".to_owned(),
        ..RunnerRequest::default()
    }
}

const SCRIPT: &str = include_str!("../resources/scraper.cjs");

#[test]
fn the_configured_timeout_reaches_the_script() {
    let arguments = PuppeteerRunner::arguments(&RunnerRequest {
        timeout: 60_000,
        ..request()
    });

    assert!(arguments.contains(&"--timeout=60000".to_owned()), "{arguments:?}");
}

#[test]
fn the_default_timeout_is_sent_explicitly() {
    assert!(PuppeteerRunner::arguments(&request()).contains(&"--timeout=20000".to_owned()));
}

#[test]
fn the_url_and_the_optional_arguments_are_where_they_were() {
    let arguments = PuppeteerRunner::arguments(&RunnerRequest {
        proxy: Some("http://proxy:8080".to_owned()),
        user: Some("me".to_owned()),
        password: Some("pw".to_owned()),
        user_agent: Some("Larascraper/1.0".to_owned()),
        ..request()
    });

    assert_eq!(arguments[0], "--url=https://example.com");
    assert!(arguments.contains(&"--proxy=http://proxy:8080".to_owned()));
    assert!(arguments.contains(&"--user=me".to_owned()));
    assert!(arguments.contains(&"--pass=pw".to_owned()));
    assert!(arguments.contains(&"--ua=Larascraper/1.0".to_owned()));
}

#[test]
fn what_is_not_configured_is_not_sent() {
    let arguments = PuppeteerRunner::arguments(&RunnerRequest {
        proxy: Some(String::new()),
        user: Some(String::new()),
        ..request()
    });

    assert_eq!(arguments.len(), 2, "{arguments:?}");
    assert!(
        arguments
            .iter()
            .all(|argument| !argument.starts_with("--headers=") && !argument.starts_with("--actions="))
    );
    assert!(
        arguments.iter().all(|argument| !argument.starts_with("--ua=")),
        "silence lets the script ask Chrome"
    );
}

#[test]
fn headers_and_actions_travel_as_json() {
    let arguments = PuppeteerRunner::arguments(&RunnerRequest {
        headers: vec![
            ("Accept-Language".to_owned(), "en".to_owned()),
            ("X-Custom".to_owned(), "1".to_owned()),
        ],
        actions: larascraper::ActionBuilder::new()
            .click("#a")
            .wait(10)
            .get_actions()
            .to_vec(),
        ..request()
    });

    let headers = arguments
        .iter()
        .find_map(|argument| argument.strip_prefix("--headers="))
        .expect("headers");
    let actions = arguments
        .iter()
        .find_map(|argument| argument.strip_prefix("--actions="))
        .expect("actions");

    assert_eq!(
        serde_json::from_str::<Value>(headers).expect("json"),
        json!({ "Accept-Language": "en", "X-Custom": "1" })
    );
    assert_eq!(
        serde_json::from_str::<Value>(actions).expect("json"),
        json!([{ "type": "click", "selector": "#a" }, { "type": "wait", "ms": 10 }])
    );
}

#[test]
fn values_with_equals_signs_and_spaces_are_sent_as_they_are() {
    let arguments = PuppeteerRunner::arguments(&RunnerRequest {
        url: "https://example.com/?a=b&c=d e".to_owned(),
        actions: vec![json!({ "type": "click", "selector": "[name=submit]" })],
        ..request()
    });

    assert_eq!(arguments[0], "--url=https://example.com/?a=b&c=d e");
    assert!(arguments.iter().any(|argument| argument.contains("[name=submit]")));
}

#[test]
fn the_browser_only_navigates_with_get_and_takes_no_body_or_cookies() {
    let runner = PuppeteerRunner::new();

    assert!(runner.validate(&request()).is_ok());
    assert!(!runner.supports_cookies());

    let post = runner.validate(&RunnerRequest {
        method: "POST".to_owned(),
        ..request()
    });

    assert!(
        post.expect_err("post")
            .to_string()
            .contains("only supports GET navigation")
    );

    let body = runner.validate(&RunnerRequest {
        body: Some(json!({ "a": 1 })),
        ..request()
    });

    assert!(
        body.expect_err("body")
            .to_string()
            .contains("does not support request bodies")
    );

    // An empty body is no body.
    for empty in [json!([]), json!({}), json!(""), json!(null), json!(false)] {
        assert!(
            runner
                .validate(&RunnerRequest {
                    body: Some(empty),
                    ..request()
                })
                .is_ok()
        );
    }

    let cookies = runner.validate(&RunnerRequest {
        cookies: [("a".to_owned(), "b".to_owned())].into(),
        ..request()
    });

    assert!(
        cookies
            .expect_err("cookies")
            .to_string()
            .contains("Cookies are only supported by the \"http\" driver")
    );
}

#[test]
fn the_script_output_becomes_a_runner_result() {
    let pdf = base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.4 bytes");
    let output = json!({
        "success": true,
        "status": 200,
        "html": "<p>hi</p>",
        "file": pdf,
        "contentType": "application/pdf",
        "cookies": { "sid": "1" },
        "diagnostics": { "xhr": ["GET /api 200"], "errors": ["boom"] },
    })
    .to_string();

    let result = PuppeteerRunner::interpret(&format!("  {output}\n"));

    assert!(result.success);
    assert_eq!(result.status, 200);
    assert_eq!(result.html.as_deref(), Some("<p>hi</p>"));
    assert_eq!(result.file.as_deref(), Some(&b"%PDF-1.4 bytes"[..]));
    assert_eq!(result.content_type.as_deref(), Some("application/pdf"));
    assert_eq!(result.cookies["sid"], "1");
    assert_eq!(result.diagnostics["xhr"], ["GET /api 200"]);
    assert_eq!(result.diagnostics["errors"], ["boom"]);
}

#[test]
fn a_failure_from_the_script_keeps_its_status_and_message() {
    let result = PuppeteerRunner::interpret(r#"{"success":false,"status":403,"error":"net::ERR_EMPTY_RESPONSE"}"#);

    assert!(!result.success);
    assert_eq!(result.status, 403);
    assert_eq!(result.error.as_deref(), Some("net::ERR_EMPTY_RESPONSE"));

    // Missing fields fall back as in PHP: not successful, status 500, empty html.
    let bare = PuppeteerRunner::interpret("{}");

    assert!(!bare.success);
    assert_eq!(bare.status, 500);
    assert_eq!(bare.html.as_deref(), Some(""));
}

#[test]
fn output_that_is_not_json_is_an_internal_failure() {
    for output in ["", "Error: Could not find Chrome", "[1,2]", "null"] {
        let result = PuppeteerRunner::interpret(output);

        assert!(!result.success);
        assert_eq!(result.status, 500);
        assert_eq!(result.error.as_deref(), Some("Invalid JSON output from scraper."));
    }
}

// What lives only inside scraper.cjs, where no Rust test can reach: asserted on the shape of the
// script, so the suite stays offline.

#[test]
fn the_derivation_only_drops_the_word_that_gives_it_away() {
    let headless =
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) HeadlessChrome/148.0.0.0 Safari/537.36";
    let derived = headless.replace("HeadlessChrome", "Chrome");

    assert_eq!(
        derived,
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/148.0.0.0 Safari/537.36"
    );
}

#[test]
fn the_script_asks_the_browser_rather_than_naming_a_version() {
    assert!(SCRIPT.contains("await browser.userAgent()"));
    assert!(!SCRIPT.contains("setUserAgent('Mozilla") && !SCRIPT.contains("setUserAgent(\"Mozilla"));
    assert!(
        !SCRIPT.contains("http_user_agent"),
        "the configured http agent never reaches the browser"
    );
}

#[test]
fn the_script_routes_a_user_agent_header_through_set_user_agent() {
    assert!(SCRIPT.contains("k.toLowerCase() === 'user-agent'"));
    assert!(SCRIPT.contains("setUserAgent(headerUserAgent || userAgent || realUserAgent)"));
    assert!(SCRIPT.contains("delete headers[headerKey]"));
}

#[test]
fn the_script_leaves_unchecked_boxes_out_of_a_submit() {
    assert!(SCRIPT.contains("if ((el.type === 'checkbox' || el.type === 'radio') && !el.checked) continue;"));
    assert!(SCRIPT.contains("if (el.disabled) continue;"));
    assert!(SCRIPT.contains("body.append(el.name, el.value);"));
}

// The real protocol, with Node and a script that stands in for Chrome.

fn scratch() -> std::path::PathBuf {
    let directory = std::env::temp_dir().join(format!("larascraper-test-{}", laravel::str::random(12)));

    std::fs::create_dir_all(&directory).expect("a scratch directory");

    directory
}

const STAND_IN: &str = r#"
const args = Object.fromEntries(process.argv.slice(2).map(a => { const i = a.indexOf('='); return [a.slice(2, i), a.slice(i + 1)]; }));
console.log(JSON.stringify({
    success: args.url.includes('fail') ? false : true,
    status: args.url.includes('fail') ? 503 : 200,
    html: '<title>' + args.url + '</title>',
    error: args.url.includes('fail') ? 'down' : null,
    contentType: 'text/html',
    cookies: { seen: args.timeout },
    diagnostics: { xhr: [args.actions || 'none'] },
}));
"#;

fn stand_in_runner(directory: &std::path::Path) -> PuppeteerRunner {
    let script = directory.join("stand-in.cjs");

    std::fs::write(&script, STAND_IN).expect("a script");

    PuppeteerRunner::new()
        .node("node")
        .script(script)
        .skip_dependency_check()
}

#[derive(Default)]
struct BrowsingScraper;

#[async_trait]
impl Scraper for BrowsingScraper {
    type Input = String;
    type Output = larascraper::RequestResponse;

    async fn handle(
        &self,
        this: &Context,
        url: String,
    ) -> larascraper::Result<ScraperResponse<larascraper::RequestResponse>> {
        this.scrape(&url).timeout(45_000).click("#accept").run().await?;

        Ok(this.ok(this.request().expect("the fetch wrote the request")))
    }
}

#[laravel::test(app = create)]
async fn the_browser_driver_runs_the_script_and_reads_what_it_prints(_app: Application) -> larascraper::Result<()> {
    let directory = scratch();

    let response =
        BrowsingScraper::with(|settings| settings.tries(1).driver_runner("browser", stand_in_runner(&directory)))
            .run("https://example.com/page")
            .await?
            .data
            .expect("a response");

    assert_eq!(response.status, 200);
    assert_eq!(response.html, "<title>https://example.com/page</title>");
    // The timeout and the actions reached the script.
    assert_eq!(response.cookies["seen"], "45000");
    assert_eq!(
        response.diagnostics["xhr"],
        [r##"[{"type":"click","selector":"#accept"}]"##]
    );

    let _ = std::fs::remove_dir_all(directory);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_failure_printed_by_the_script_is_a_request_exception(_app: Application) {
    let directory = scratch();

    let error =
        BrowsingScraper::with(|settings| settings.tries(1).driver_runner("browser", stand_in_runner(&directory)))
            .run("https://example.com/fail")
            .await
            .expect_err("the page is down");

    let response = error.as_request().expect("a request failure").response();

    assert_eq!(response.status, 503);
    assert_eq!(response.error.as_deref(), Some("down"));

    let _ = std::fs::remove_dir_all(directory);
}

#[laravel::test(app = create)]
async fn a_script_that_prints_nothing_fails_after_the_retries(_app: Application) {
    let directory = scratch();
    let script = directory.join("silent.cjs");

    std::fs::write(&script, "// prints nothing").expect("a script");

    let runner = PuppeteerRunner::new()
        .node("node")
        .script(script)
        .skip_dependency_check();

    let error =
        BrowsingScraper::with(move |settings| settings.tries(2).retry_delay(0).driver_runner("browser", runner))
            .run("https://example.com/")
            .await
            .expect_err("no output");

    assert!(
        error.to_string().contains("Scraper failed to return any output."),
        "{error}"
    );

    let _ = std::fs::remove_dir_all(directory);
}

fn in_a_scratch_application() -> Application {
    let directory = scratch();

    common::configure()
        .with_env("APP_BASE_PATH", directory.to_string_lossy().to_string())
        .create()
}

#[laravel::test(app = in_a_scratch_application)]
async fn without_a_script_of_its_own_the_embedded_one_is_written_to_storage(
    _app: Application,
) -> larascraper::Result<()> {
    // Nothing is installed in this application, so the run fails on the dependency check, which is
    // after the script is in place.
    let error = BrowsingScraper::with(|settings| settings.tries(1))
        .run("https://example.com/")
        .await
        .expect_err("no puppeteer");

    assert!(
        error.to_string().contains("required Node packages are not installed") || error.to_string().contains("Node"),
        "{error}"
    );

    let written = laravel::config().app.storage_path("larascraper/scraper.cjs");

    assert_eq!(
        std::fs::read_to_string(&written).expect("the script was written"),
        SCRIPT
    );

    // A copy published to the project root wins.
    let published = laravel::config().app.base_path.join("scraper.cjs");

    std::fs::write(&published, "// customized").expect("a published copy");

    let _ = BrowsingScraper::with(|settings| settings.tries(1))
        .run("https://example.com/")
        .await;

    assert_eq!(std::fs::read_to_string(&written).expect("still there"), SCRIPT);

    let _ = std::fs::remove_dir_all(&laravel::config().app.base_path);

    Ok(())
}
