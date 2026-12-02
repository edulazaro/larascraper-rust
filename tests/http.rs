mod common;

use larascraper::{HttpRunner, Proxy};
use laravel::http::client;
use laravel::testing::prelude::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use common::{create, fetch, with_config};

#[laravel::test(app = create)]
async fn it_fetches_a_url_and_normalizes_the_result(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with(
        "*",
        client::response()
            .header("content-type", "text/html; charset=utf-8")
            .body("<html><title>Hi</title></html>"),
    );

    let response = fetch("https://example.com", |chain| chain).await?;

    assert_eq!(response.status, 200);
    assert_eq!(response.html, "<html><title>Hi</title></html>");
    assert_eq!(response.content_type.as_deref(), Some("text/html; charset=utf-8"));
    assert!(response.file.is_none());
    assert!(response.error.is_none());

    Ok(())
}

#[laravel::test(app = create)]
async fn a_binary_response_is_exposed_as_a_captured_file(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with(
        "*",
        client::response()
            .header("content-type", "application/pdf")
            .body("%PDF-1.7 not really"),
    );

    let response = fetch("https://example.com/a.pdf", |chain| chain).await?;
    let file = response.file.expect("a captured file");

    assert_eq!(response.html, "");
    assert_eq!(file.bytes(), b"%PDF-1.7 not really");
    assert_eq!(file.content_type(), Some("application/pdf"));
    assert_eq!(file.size(), 19);

    Ok(())
}

#[laravel::test(app = create)]
async fn a_json_response_is_kept_as_text(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with("*", json!({ "ok": true }));

    let response = fetch("https://example.com/api", |chain| chain).await?;

    assert!(response.file.is_none());
    assert_eq!(response.html, r#"{"ok":true}"#);

    Ok(())
}

#[test]
fn binary_detection_follows_the_content_type_then_the_magic_numbers() {
    assert!(!HttpRunner::looks_binary(Some("text/html; charset=utf-8"), b"<html>"));
    assert!(!HttpRunner::looks_binary(Some("application/json"), b"{}"));
    assert!(!HttpRunner::looks_binary(Some("application/xhtml+xml"), b"<x/>"));
    assert!(!HttpRunner::looks_binary(Some("image/svg+xml"), b"<svg/>"));
    assert!(HttpRunner::looks_binary(Some("application/pdf"), b"x"));
    assert!(HttpRunner::looks_binary(Some("application/octet-stream"), b"x"));
    assert!(HttpRunner::looks_binary(Some("image/png"), b"x"));
    assert!(HttpRunner::looks_binary(Some("font/woff2"), b"x"));
    assert!(HttpRunner::looks_binary(None, b"%PDF-1.4"));
    assert!(HttpRunner::looks_binary(None, b"PK\x03\x04zip"));
    assert!(HttpRunner::looks_binary(None, b"\xFF\xD8\xFFjpeg"));
    assert!(!HttpRunner::looks_binary(None, b"<html>"));
}

#[laravel::test(app = create)]
async fn it_reports_a_failed_status(_app: Application) {
    let _http = client::fake().with("*", client::response().status(500));

    let error = fetch("https://example.com", |chain| chain)
        .await
        .expect_err("a 500 fails");
    let response = error.as_request().expect("a request failure").response();

    assert_eq!(response.status, 500);
    assert_eq!(response.error.as_deref(), Some("HTTP 500"));
}

#[laravel::test(app = create)]
async fn it_sends_a_post_with_a_form_body(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://example.com/search", |chain| {
        chain.post(json!({ "q": "zelda", "page": 2 }))
    })
    .await?;

    http.assert_sent(|request| {
        request.method() == laravel::http::Method::POST
            && request.header("content-type") == Some("application/x-www-form-urlencoded")
            && String::from_utf8_lossy(request.body()).contains("q=zelda")
            && String::from_utf8_lossy(request.body()).contains("page=2")
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn it_sends_a_post_with_a_json_body(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://example.com/api", |chain| {
        chain.post_with(json!({ "ids": [1, 2, 3] }), "json")
    })
    .await?;

    http.assert_sent(|request| {
        request.header("content-type") == Some("application/json") && request.data()["ids"] == json!([1, 2, 3])
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn the_method_and_body_can_be_set_apart(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://example.com/items/4", |chain| {
        chain.method("put").body(json!({ "name": "Bike" })).as_json()
    })
    .await?;

    http.assert_sent(|request| request.method() == laravel::http::Method::PUT && request.data()["name"] == "Bike");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_nested_form_body_is_encoded_like_http_build_query(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://example.com/f", |chain| {
        chain.post(json!({ "filter": { "tags": ["a", "b"], "on": true }, "skip": null }))
    })
    .await?;

    http.assert_sent(|request| {
        let body = String::from_utf8_lossy(request.body()).into_owned();

        body.contains("filter%5Btags%5D%5B0%5D=a")
            && body.contains("filter%5Btags%5D%5B1%5D=b")
            && body.contains("filter%5Bon%5D=1")
            && !body.contains("skip")
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn it_sends_cookies_to_their_domain(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://shop.example.com/", |chain| {
        chain.cookies_for([("JSESSIONID", "abc"), ("theme", "dark")], "example.com")
    })
    .await?;

    http.assert_sent(|request| request.header("cookie") == Some("JSESSIONID=abc; theme=dark"));

    // A cookie for another domain is not sent, as in a cookie jar.
    let http = client::fake();

    fetch("https://shop.example.com/", |chain| {
        chain.cookies_for([("a", "b")], "elsewhere.org")
    })
    .await?;

    http.assert_sent(|request| request.header("cookie").is_none());

    // Without a domain, the host of the URL is the domain.
    let http = client::fake();

    fetch("https://shop.example.com/", |chain| chain.cookies([("a", "b")])).await?;

    http.assert_sent(|request| request.header("cookie") == Some("a=b"));

    Ok(())
}

#[laravel::test(app = create)]
async fn it_returns_response_cookies(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with(
        "*",
        client::response().header("set-cookie", "JSESSIONID=xyz; Path=/; HttpOnly"),
    );

    let response = fetch("https://example.com", |chain| chain).await?;

    assert_eq!(response.cookies.get("JSESSIONID").map(String::as_str), Some("xyz"));

    Ok(())
}

#[test]
fn set_cookie_lines_keep_the_first_pair_and_drop_the_attributes() {
    let cookies = HttpRunner::parse_set_cookies([
        "JSESSIONID=xyz; Path=/; HttpOnly",
        "  theme=dark; Max-Age=60",
        "empty=; Secure",
        "not a cookie",
        "=nameless",
    ]);

    assert_eq!(cookies.len(), 3);
    assert_eq!(cookies["JSESSIONID"], "xyz");
    assert_eq!(cookies["theme"], "dark");
    assert_eq!(cookies["empty"], "");
}

fn configured_agent() -> Application {
    with_config(|section| section.http_user_agent = "Configured/2.0".to_owned())
}

#[laravel::test(app = configured_agent)]
async fn the_http_driver_falls_back_to_the_configured_agent(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://example.com", |chain| chain).await?;

    http.assert_sent(|request| request.header("user-agent") == Some("Configured/2.0"));

    // The scraper's own agent still wins.
    let http = client::fake();

    fetch("https://example.com", |chain| chain.user_agent("Mine/1.0")).await?;

    http.assert_sent(|request| request.header("user-agent") == Some("Mine/1.0"));

    Ok(())
}

fn silent_agent() -> Application {
    with_config(|section| section.http_user_agent = String::new())
}

#[laravel::test(app = silent_agent)]
async fn an_empty_configuration_claims_nothing(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://example.com", |chain| chain).await?;

    // The client then introduces itself with its own name, which is the old behaviour.
    http.assert_sent(|request| {
        request
            .header("user-agent")
            .is_some_and(|agent| !agent.starts_with("Mozilla"))
    });

    assert_eq!(HttpRunner::resolve_user_agent(None), None);
    assert_eq!(
        HttpRunner::resolve_user_agent(Some("Explicit/1")).as_deref(),
        Some("Explicit/1")
    );

    Ok(())
}

#[laravel::test(app = create)]
async fn the_default_agent_is_a_browser_not_a_script(_app: Application) {
    let agent = HttpRunner::resolve_user_agent(None).expect("a default");

    assert_eq!(agent, HttpRunner::DEFAULT_USER_AGENT);
    assert!(agent.starts_with("Mozilla/5.0"));
    assert!(!agent.to_lowercase().contains("headless"));
}

#[test]
fn proxy_url_embeds_encoded_credentials_and_keeps_the_scheme() {
    assert_eq!(HttpRunner::proxy_url("1.2.3.4:80", None, None), "1.2.3.4:80");
    assert_eq!(HttpRunner::proxy_url("1.2.3.4:80", Some(""), Some("x")), "1.2.3.4:80");
    assert_eq!(
        HttpRunner::proxy_url("1.2.3.4:80", Some("user"), Some("p:w")),
        "user:p%3Aw@1.2.3.4:80"
    );
    assert_eq!(
        HttpRunner::proxy_url("socks5://1.2.3.4:1080", Some("us er"), Some("secret")),
        "socks5://us%20er:secret@1.2.3.4:1080"
    );
    assert_eq!(
        HttpRunner::proxy_url("http://h:1", Some("only"), None),
        "http://only@h:1"
    );
}

#[laravel::test(app = create)]
async fn without_a_proxy_credentials_are_the_targets_basic_auth(_app: Application) -> larascraper::Result<()> {
    let http = client::fake();

    fetch("https://example.com", |chain| chain.proxy_with("", "user", "secret")).await?;

    http.assert_sent(|request| {
        request
            .header("authorization")
            .is_some_and(|value| value.starts_with("Basic "))
    });

    Ok(())
}

/// A tiny forward proxy: it answers one request and reports the request line and headers it got.
async fn forward_proxy() -> (String, tokio::task::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let address = listener.local_addr().expect("an address").to_string();

    let handle = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("a connection");
        let mut received = Vec::new();
        let mut buffer = [0u8; 2048];

        loop {
            let read = socket.read(&mut buffer).await.expect("a read");

            received.extend_from_slice(&buffer[..read]);

            if read == 0 || received.windows(4).any(|window| window == b"\r\n\r\n") {
                break;
            }
        }

        let body = "<html><title>via proxy</title></html>";

        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .expect("a write");

        String::from_utf8_lossy(&received).into_owned()
    });

    (address, handle)
}

#[laravel::test(app = create)]
async fn a_request_goes_through_the_proxy_with_its_credentials(_app: Application) -> larascraper::Result<()> {
    let (address, seen) = forward_proxy().await;

    let url = format!("http://{address}");
    let response = fetch("http://target.invalid/page", move |chain| {
        chain.proxy_with(&url, "user", "secret")
    })
    .await?;

    assert_eq!(response.status, 200);
    assert!(response.html.contains("via proxy"));

    let received = seen.await.expect("the proxy saw the request");

    assert!(
        received.starts_with("GET http://target.invalid/page HTTP/1.1"),
        "{received}"
    );
    // The credentials are the proxy's, not the target's.
    assert!(
        received.to_lowercase().contains("proxy-authorization: basic "),
        "{received}"
    );
    assert!(!received.to_lowercase().contains("\r\nauthorization:"), "{received}");

    Ok(())
}

fn dead_pool() -> Application {
    with_config(|section| section.proxies = vec![Proxy::new("127.0.0.1:1")])
}

#[laravel::test(app = dead_pool)]
async fn a_configured_proxy_is_used_when_the_scraper_sets_none(_app: Application) {
    // The only proxy of the pool refuses connections, so the request fails: it went through it.
    let error = fetch("http://target.invalid/", |chain| chain)
        .await
        .expect_err("the proxy is down");

    assert_eq!(error.as_request().expect("a request failure").response().status, 0);
}

#[laravel::test(app = create)]
async fn a_malformed_proxy_is_a_failed_request_not_a_direct_one(_app: Application) {
    let error = fetch("http://target.invalid/", |chain| chain.proxy("http://[::bad"))
        .await
        .expect_err("a bad proxy");

    let response = error.as_request().expect("a request failure").response();

    assert_eq!(response.status, 0);
    assert!(response.error.as_deref().unwrap_or_default().contains("Invalid proxy"));
}

#[laravel::test(app = create)]
async fn a_transport_failure_surfaces_as_status_zero(_app: Application) {
    let _http = client::fake().with("*", client::failed_connection());

    let error = fetch("https://example.com", |chain| chain)
        .await
        .expect_err("no connection");
    let response = error.as_request().expect("a request failure").response();

    assert_eq!(response.status, 0);
    assert!(response.error.is_some());
}

#[laravel::test(app = create)]
async fn a_latin1_page_is_read_through_its_meta_charset(_app: Application) -> larascraper::Result<()> {
    let html = b"<html><head><meta charset=\"iso-8859-1\"><title>Se\xf1or Ni\xf1o</title></head></html>".to_vec();
    let _http = client::fake().with("*", client::response().header("content-type", "text/html").body(html));

    let response = fetch("https://example.com", |chain| chain).await?;

    assert!(response.html.contains("Señor Niño"), "{}", response.html);

    Ok(())
}

#[laravel::test(app = create)]
async fn the_charset_of_the_header_is_honoured(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with(
        "*",
        client::response()
            .header("content-type", "text/html; charset=windows-1252")
            .body(b"<p>caf\xe9 \x80</p>".to_vec()),
    );

    let response = fetch("https://example.com", |chain| chain).await?;

    assert_eq!(response.html, "<p>café €</p>");

    Ok(())
}

#[laravel::test(app = create)]
async fn bytes_that_are_not_utf8_and_declare_nothing_are_read_as_latin1(_app: Application) -> larascraper::Result<()> {
    let _http = client::fake().with("*", client::response().body(b"<p>ma\xf1ana</p>".to_vec()));

    let response = fetch("https://example.com", |chain| chain).await?;

    assert_eq!(response.html, "<p>mañana</p>");

    Ok(())
}
