mod common;

use async_trait::async_trait;
use larascraper::{Context, Scraper, ScraperResponse};
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;

fn create() -> Application {
    let base = std::env::temp_dir().join(format!("larascraper-deps-{}", laravel::str::random(12)));

    common::configure()
        .with_env("APP_BASE_PATH", base.to_string_lossy().to_string())
        .create()
}

#[derive(Default)]
struct Browsing;

#[async_trait]
impl Scraper for Browsing {
    type Input = ();
    type Output = String;

    async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<String>> {
        this.scrape("https://example.com/").run().await
    }
}

// One test for the whole story, since the check runs once per process and remembers it passed.
#[laravel::test(app = create)]
async fn missing_node_packages_say_what_to_run_and_a_working_install_is_checked_once(
    _app: Application,
) -> larascraper::Result<()> {
    let output = r#"{"success":true,"status":200,"html":"<p>ok</p>"}"#;

    let processes = process::fake()
        .with("which node", "/usr/bin/node\n")
        .with(
            "node -e *",
            process::result()
                .exit_code(1)
                .error_output("Cannot find module 'puppeteer'"),
        )
        .with("node *", output);

    let error = Browsing::with(|settings| settings.tries(1))
        .run(())
        .await
        .expect_err("not installed");
    let message = error.to_string();

    assert!(
        message.contains("the required Node packages are not installed"),
        "{message}"
    );
    assert!(
        message.contains("npm install puppeteer puppeteer-extra puppeteer-extra-plugin-stealth"),
        "{message}"
    );
    assert!(message.contains("larascraper:install"), "{message}");

    processes.assert_not_ran("node *scraper.cjs*");

    // Installed now.
    let processes = process::fake()
        .with("which node", "/usr/bin/node\n")
        .with("node -e *", process::result())
        .with("node *", output);

    let result = Browsing::with(|settings| settings.tries(1)).run(()).await?;

    assert_eq!(result.data.as_deref(), Some("<p>ok</p>"));

    processes.assert_ran_where(|process: &Invocation| {
        process.program() == "node"
            && process
                .arguments()
                .iter()
                .any(|argument| argument.to_string_lossy().ends_with("scraper.cjs"))
            && process
                .arguments()
                .iter()
                .any(|argument| argument == "--url=https://example.com/")
    });

    // The next run does not check again.
    let processes = process::fake()
        .with("which node", "/usr/bin/node\n")
        .with("node *", output);

    Browsing::with(|settings| settings.tries(1)).run(()).await?;

    processes.assert_not_ran("node -e *");

    Ok(())
}
