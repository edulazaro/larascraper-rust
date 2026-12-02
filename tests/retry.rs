mod common;

use larascraper::RequestResponse;
use laravel::http::client;
use laravel::testing::prelude::*;
use tokio::time::Instant;

use common::{Chained, create, fetch};

#[laravel::test(app = create)]
async fn it_retries_a_retriable_status_until_it_succeeds(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with(
        "example.com/*",
        client::sequence().push(503).push(502).push("<html>finally</html>"),
    );

    let response = fetch("https://example.com/flaky", |chain| chain.retry(3, 0)).await?;

    assert_eq!(response.status, 200);
    assert_eq!(response.html, "<html>finally</html>");
    http.assert_sent_count(3);

    Ok(())
}

#[laravel::test(app = create)]
async fn it_fails_fast_on_a_non_retriable_status(_app: Application) {
    let http = client::fake().with("*", 404);

    let error = fetch("https://example.com/missing", |chain| chain.retry(3, 0))
        .await
        .expect_err("a 404 fails");

    assert_eq!(error.as_request().expect("a request failure").response().status, 404);
    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn every_transient_status_is_retried(_app: Application) {
    for status in [408, 429, 500, 502, 503, 504] {
        let http = client::fake().with("*", status);

        let error = fetch("https://example.com", |chain| chain.retry(2, 0))
            .await
            .expect_err("it keeps failing");

        assert_eq!(error.as_request().expect("a request failure").response().status, status);
        http.assert_sent_count(2);
    }
}

#[laravel::test(app = create)]
async fn a_403_without_another_exit_is_not_retried(_app: Application) {
    let http = client::fake().with("*", 403);

    let _ = fetch("https://example.com", |chain| chain.retry(3, 0))
        .await
        .expect_err("refused");

    http.assert_sent_count(1);
}

#[laravel::test(app = create)]
async fn a_transport_failure_is_status_zero_and_is_not_retried(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with(
        "*",
        client::sequence().push(client::failed_connection()).push("<p>back</p>"),
    );

    // A failure with no response is a status of 0, which is not in the list of transient statuses:
    // it fails without another attempt, exactly as in the PHP package.
    let error = fetch("https://example.com", |chain| chain.retry(3, 0))
        .await
        .expect_err("no connection");

    assert_eq!(error.as_request().expect("a request failure").response().status, 0);
    http.assert_sent_count(1);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_delay_between_attempts_is_the_retry_delay(_app: Application) {
    tokio::time::pause();

    let _http = client::fake().with("*", 503);
    let started = Instant::now();

    let _ = fetch("https://example.com", |chain| chain.retry(3, 15))
        .await
        .expect_err("it keeps failing");

    // Two waits between three attempts, and none after the last.
    assert_eq!(started.elapsed().as_secs(), 30);
}

#[laravel::test(app = create)]
async fn no_attempts_means_no_request(_app: Application) {
    let http = client::fake();

    let error = fetch("https://example.com", |chain| chain.retry(0, 0))
        .await
        .expect_err("nothing was asked");

    assert_eq!(error.as_request().expect("a request failure").response().status, 0);
    http.assert_nothing_sent();
}

#[test]
fn request_response_successful_boundary() {
    let at = |status| RequestResponse {
        status,
        ..RequestResponse::default()
    };

    assert!(!at(199).successful());
    assert!(at(200).successful());
    assert!(at(299).successful());
    assert!(!at(300).successful());
    assert!(!at(0).successful());

    let _ = Chained;
}
