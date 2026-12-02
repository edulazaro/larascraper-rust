mod common;

use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;

fn scratch() -> Application {
    let base = std::env::temp_dir().join(format!("larascraper-console-{}", laravel::str::random(12)));

    std::fs::create_dir_all(&base).expect("a base path");

    common::configure()
        .with_env("APP_BASE_PATH", base.to_string_lossy().to_string())
        .create()
}

fn base() -> std::path::PathBuf {
    laravel::config().app.base_path.clone()
}

#[laravel::test(app = scratch)]
async fn make_scraper_writes_the_class_from_the_stub(app: Application) {
    app.command("make:scraper BikeScraper")
        .await
        .assert_successful()
        .assert_error_output_contains("created successfully")
        .assert_output_contains("pub mod bike_scraper;");

    let written = std::fs::read_to_string(base().join("src/scrapers/bike_scraper.rs")).expect("the file");

    assert!(written.contains("pub struct BikeScraper;"));
    assert!(written.contains("impl Scraper for BikeScraper"));
    assert!(!written.contains("{{ class }}"));
}

#[laravel::test(app = scratch)]
async fn make_scraper_refuses_to_overwrite_and_accepts_folders(app: Application) {
    app.command("make:scraper BikeScraper").await.assert_successful();
    app.command("make:scraper BikeScraper")
        .await
        .assert_failed()
        .assert_error_output_contains("Scraper already exists.");

    app.command("make:scraper shops/CarScraper").await.assert_successful();

    assert!(base().join("src/scrapers/shops/car_scraper.rs").is_file());
    assert!(
        std::fs::read_to_string(base().join("src/scrapers/shops/car_scraper.rs"))
            .expect("the file")
            .contains("pub struct CarScraper;")
    );
}

#[laravel::test(app = scratch)]
async fn list_scrapers_lists_them_including_subfolders(app: Application) {
    app.command("list:scrapers")
        .await
        .assert_successful()
        .assert_error_output_contains("No scrapers found in");

    app.command("make:scraper BikeScraper").await.assert_successful();
    app.command("make:scraper shops/CarScraper").await.assert_successful();

    std::fs::write(base().join("src/scrapers/mod.rs"), "pub mod bike_scraper;").expect("a mod file");

    app.command("list:scrapers")
        .await
        .assert_successful()
        .assert_error_output_contains("Available Scrapers:")
        .assert_output_contains("- scrapers::bike_scraper")
        .assert_output_contains("- scrapers::shops::car_scraper")
        .assert_output_missing("scrapers::mod");
}

#[laravel::test(app = scratch)]
async fn list_scrapers_warns_when_the_folder_is_empty(app: Application) {
    std::fs::create_dir_all(base().join("src/scrapers")).expect("an empty folder");

    app.command("list:scrapers")
        .await
        .assert_successful()
        .assert_error_output_contains("No scraper files found in");
}

#[laravel::test(app = scratch)]
async fn install_installs_the_node_packages_and_chrome(app: Application) {
    let processes = process::fake();

    app.command("larascraper:install")
        .await
        .assert_successful()
        .assert_error_output_contains(
            "Installing Node packages: puppeteer puppeteer-extra puppeteer-extra-plugin-stealth",
        )
        .assert_error_output_contains("Larascraper installed.");

    processes.assert_ran("npm install puppeteer puppeteer-extra puppeteer-extra-plugin-stealth");
    processes.assert_ran("npx --yes puppeteer browsers install chrome");
    processes.assert_ran_times("npm install tesseract.js jimp", 0);
    assert!(!base().join("scraper.cjs").exists());
}

#[laravel::test(app = scratch)]
async fn install_options_skip_publish_and_extend(app: Application) {
    let processes = process::fake();

    app.command("larascraper:install --no-npm --no-browser")
        .await
        .assert_successful()
        .assert_error_output_contains("Skipping npm install")
        .assert_error_output_contains("Skipping the Chrome download");

    processes.assert_nothing_ran();

    app.command("larascraper:install --no-browser --captcha --publish")
        .await
        .assert_successful()
        .assert_error_output_contains("Publishing scraper.cjs");

    processes.assert_ran("npm install tesseract.js jimp");
    processes.assert_ran_where(|process: &Invocation| process.path() == base());
    assert_eq!(
        std::fs::read_to_string(base().join("scraper.cjs")).expect("published"),
        include_str!("../resources/scraper.cjs")
    );
}

#[laravel::test(app = scratch)]
async fn install_fails_with_the_command_to_run_by_hand(app: Application) {
    let _processes = process::fake().with("npm install *", process::result().exit_code(1));

    app.command("larascraper:install")
        .await
        .assert_failed()
        .assert_error_output_contains("npm install failed. Run it manually:");

    let _processes = process::fake().with("npx *", process::result().exit_code(1));

    app.command("larascraper:install")
        .await
        .assert_failed()
        .assert_error_output_contains("Chrome install failed.");
}
