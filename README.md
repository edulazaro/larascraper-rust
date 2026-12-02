![Larascraper for Laravel Rust](art/banner.png)

# Larascraper for Laravel Rust

<p align="center">
    <a href="https://github.com/edulazaro/larascraper-rust/actions/workflows/tests.yml"><img src="https://github.com/edulazaro/larascraper-rust/actions/workflows/tests.yml/badge.svg" alt="Tests"></a>
    <a href="https://crates.io/crates/larascraper"><img src="https://img.shields.io/crates/v/larascraper" alt="Crates.io"></a>
    <a href="https://crates.io/crates/larascraper"><img src="https://img.shields.io/crates/d/larascraper" alt="Downloads"></a>
    <a href="https://docs.rs/larascraper"><img src="https://img.shields.io/docsrs/larascraper" alt="Docs.rs"></a>
    <a href="https://github.com/edulazaro/larascraper-rust/blob/main/LICENSE.md"><img src="https://img.shields.io/crates/l/larascraper" alt="License"></a>
</p>

## Introduction

Larascraper splits fetching from parsing: a Scraper orchestrates the request, a Crawler turns the document into data, and a Spider drives many of them concurrently over a whole source. Two drivers, a browser one built on Puppeteer for pages that need JavaScript or interaction, and a plain HTTP one for everything else.

It is the port of [Larascraper](https://github.com/edulazaro/larascraper), the PHP package, to [Laravel Rust](https://laravel.com/rust). **It targets Laravel Rust 0.1, which is in beta, and its API follows the framework's changes until 1.0.** The behaviour, the names and this document follow the PHP package. Where Rust has no equivalent, the section says so, and the [differences](#differences-from-the-php-package) are collected at the end.

Larascraper is the scraping layer behind crowd.legal, where it scrapes official state gazettes worldwide: captcha-gated PDF viewers, scanned documents with no text layer, and search forms that may or may not return results. Released under MIT.

## Quick start

```bash
cargo add larascraper
cargo run -- make:scraper TitleScraper
```

```rust
// src/scrapers/title_scraper.rs
#[derive(Default)]
pub struct TitleScraper;

#[async_trait]
impl Scraper for TitleScraper {
    type Input = String;
    type Output = Vec<String>;

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Vec<String>>> {
        Ok(ScraperResponse::new(
            this.scrape(&url)
                .crawl("h1")      // a CSS selector (or a crawler class)
                .texts()          // every match, as strings
                .await?,
        ))
    }
}
```

```rust
let titles = TitleScraper::run("https://example.com").await?.data;   // Option<Vec<String>>
```

That is the whole loop: a Scraper to fetch, a Crawler to parse, a `ScraperResponse` to read. Everything below, Spiders, captchas, PDFs, concurrency, builds on it.

## Requirements

- Rust `1.99` or later
- Laravel Rust `0.1`
- Node.js, only for the `browser` driver

## Contents

- [Quick start](#quick-start)
- [Requirements](#requirements)
- [Install](#install)
- [Drivers (browser vs HTTP)](#drivers-browser-vs-http)
- [Basic usage](#basic-usage)
- [Writing a Crawler](#writing-a-crawler)
- [The ScraperResponse](#the-scraperresponse)
- [Handling failures (RequestException)](#handling-failures-requestexception)
- [Passing parameters (run / with / make)](#passing-parameters-run--with--make)
- [Configuration](#configuration) (proxy, throttling, timeout, headers, user agent, retries)
- [POST requests, body and cookies (HTTP driver)](#post-requests-body-and-cookies-http-driver)
- [Interacting with the page (actions)](#interacting-with-the-page-actions)
- [Conditional flow (when / repeat_until)](#conditional-flow-when--repeat_until)
- [Solving simple captchas](#solving-simple-captchas)
- [Downloading files](#downloading-files)
- [Reading a captured PDF (text / vision)](#reading-a-captured-pdf-text--vision)
- [Spiders (concurrent crawling)](#spiders-concurrent-crawling)
- [The shared Session (cookie jar)](#the-shared-session-cookie-jar)
- [Commands](#commands)
- [Testing a scraper](#testing-a-scraper)
- [Issues](#issues)
- [Examples](#examples)
- [Differences from the PHP package](#differences-from-the-php-package)

## Install

Larascraper needs **two** things: the crate, and a few Node packages that the internal Puppeteer script relies on. Cargo cannot install the Node packages for you, so it is a two step install. If you only use the `http` driver, the second step is not needed.

**1. Add the crate and register the provider** in `src/app.rs`:

```bash
cargo add larascraper
```

```rust
use larascraper::LarascraperServiceProvider;
use laravel::Application;

pub fn configure() -> ApplicationBuilder {
    Application::configure().with_providers(|providers| {
        providers.add(LarascraperServiceProvider);
    })
}
```

The provider adds the configuration and the commands. The crate is imported as `larascraper`, and it needs no Laravel Rust feature beyond the defaults you already have.

**2. Install the Node dependencies.** Just run the bundled command:

```bash
cargo run -- larascraper:install
```

That single command installs the Node packages **and** the Chrome binary Puppeteer needs. You do **not** need to run anything else.

> **Prefer to do it by hand?** Then skip the command and run these two yourself instead (this is exactly what `larascraper:install` does for you, not an extra step):
> ```bash
> npm install puppeteer puppeteer-extra puppeteer-extra-plugin-stealth
> npx puppeteer browsers install chrome
> ```

Run `larascraper:install` **in the same environment where the scraper runs** (a Docker container, say), so Chrome lands in that environment's cache. The Chrome step matters: when `node_modules` is already present, Puppeteer's automatic Chrome download is skipped, so the command installs it explicitly. If the Node packages are missing the scraper fails fast with a clear message rather than silently.

Use `--no-browser` if you provide your own Chrome via `PUPPETEER_EXECUTABLE_PATH`.

Please note that when you run the scraper via a scheduled task, chances are a non interactive terminal is used. Usually Node will be available, but it may not be the case when installing Node via NVM. In this scenario, check the **issues** section at the end.

## Drivers (browser vs HTTP)

Larascraper has **two engines**, chosen with `.driver(...)` on the fetch chain (or in the scraper's `settings()`). Worth knowing first, because every example below runs on one of them:

- **`browser`** (default): a real headless browser (Puppeteer / Chromium). Renders JavaScript and runs [actions](#interacting-with-the-page-actions) (click, type, solve captchas, capture files). Slower, and needs Node + Chrome.
- **`http`**: a plain HTTP request (Laravel Rust's HTTP client). Fast, no browser, but **cannot** render JS or run actions. Best for static pages, APIs and direct file URLs.

You pick the driver inside `handle()`, on the chain that `this.scrape(url)` returns:

```rust
// Browser (Puppeteer), the default:
this.scrape("https://whatever.com/bikes/4").run().await?;

// Plain HTTP, no browser:
this.scrape("https://whatever.com/bikes/4").driver("http").run().await?;
```

You can also make a scraper HTTP-only by declaring it once in `settings()` (`Settings::new().driver("http")`) or per call with `Scraper::with(|settings| settings.driver("http"))`.

| Driver | Renders JS | Actions | Speed | Needs Node/Chrome |
|---|---|---|---|---|
| `browser` (default) | yes | yes | Slower | yes |
| `http` | no | no | Fast | no |

Both drivers share the same fetch chain (`proxy()`, `timeout()`, `headers()`, the terminals) and both `run()` into the same `ScraperResponse`, so your `handle()` stays the same shape. Combining `driver("http")` with actions (`click()`, `type_text()`, ...) fails with a `Logic` error before anything is sent. POST, body and cookie options for the `http` driver have [their own section](#post-requests-body-and-cookies-http-driver) below.

## Basic usage

Create a scraper (manually or via the built-in command):

```bash
cargo run -- make:scraper BikeScraper
```

This writes `src/scrapers/bike_scraper.rs`; declare it in `src/scrapers/mod.rs` with `pub mod bike_scraper;`. The file looks like this:

```rust
use async_trait::async_trait;
use larascraper::{Context, Scraper, ScraperResponse};

#[derive(Default)]
pub struct BikeScraper;

#[async_trait]
impl Scraper for BikeScraper {
    type Input = String;
    type Output = String;

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
        this.scrape(&url).run().await
    }
}
```

`Input` is what `handle()` receives (a tuple when there are several parameters) and `Output` is what a successful scrape produces. Inside `handle()`, `this` is the running scraper, the `$this` of the PHP package: `this.scrape(&url)` starts a fetch chain and the terminal decides what you get back. A bare `run()` returns the raw HTML wrapped in a `ScraperResponse`. To turn that page into structured data, chain a **Crawler** class:

```rust
#[derive(Default)]
pub struct BikeScraper;

#[async_trait]
impl Scraper for BikeScraper {
    type Input = String;
    type Output = serde_json::Value;

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<serde_json::Value>> {
        this.scrape(&url)
            .crawl(BikeCrawler::class())   // parse the fetched HTML in a crawler
            .run()
            .await
    }
}
```

The Crawler is a plain type that only knows about HTML. It reads the document with `this.filter(...)` (CSS selectors over html5ever) and returns whatever data you want:

```rust
#[derive(Default)]
pub struct BikeCrawler;

impl Crawler for BikeCrawler {
    type Output = serde_json::Value;

    fn handle(&self, this: &Document) -> larascraper::Result<Self::Output> {
        Ok(json!({
            "name":  this.filter("h1").text(""),
            "price": this.filter(".price").text(""),
            "specs": this.filter("ul.specs li").each(|li| li.text("")),
        }))
    }
}
```

Now run the scraper from anywhere with the static `run()` entry point:

```rust
use crate::scrapers::BikeScraper;

let result = BikeScraper::run("https://shop.com/bikes/4").await?;

if result.success {
    let bike = result.data;   // Some({ "name": ..., "price": ..., "specs": [...] })
}
```

`BikeScraper::run(url)` is the outside entry point; the fetch chain (`this.scrape(&url).crawl(...).run()`) lives **inside** `handle()`. That is the whole loop: a Scraper to fetch, a Crawler to parse, and a `ScraperResponse` to read.

If you just need one or two values and don't want a Crawler, pass a CSS selector to `crawl()` and use the inline terminals `text()` / `texts()`:

```rust
async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Vec<String>>> {
    Ok(ScraperResponse::new(
        this.scrape(&url)
            .crawl(".bike-card h3")   // a CSS selector, not a crawler
            .texts()                  // every match (text() for the first)
            .await?,
    ))
}
```

## Writing a Crawler

A Crawler is parsing only: it receives a document and extracts data, with no idea how that document was fetched. That makes it reusable across scrapers and easy to test against a fixture.

The input is generic: an HTML string, an XML string, an arbitrary text payload, or even named parts when one fetch yields more than one document.

You implement `Crawler` and its `handle()`, which receives the document as `this`. Inside it you have:

- **`this.filter(css_selector)`** returns a node list over the HTML document, so you can chain `.text("")`, `.attr("href")`, `.each(...)`, `.count()` and the rest of the [node API](#the-node-api).
- **`this.filter_xml(css_selector)`** filters the input as **XML** instead. `filter_xml("item")` matches `<item>`, names are case sensitive, and a prefixed one such as `dc:creator` is `dc|creator`.
- **`this.raw()`** returns the untouched input, so you can parse it with a regex, `serde_json`, or read the named parts directly.
- **`this.html()`** returns the full HTML of the document, if you need the raw string.

`filter()` and `html()` need a string input; called on parts they panic with a clear message pointing you at `raw()`. `try_filter()`, `try_filter_xml()` and `try_html()` return the same message as a `Logic` error instead, and so does an invalid selector.

```rust
#[derive(Default)]
pub struct BikeCrawler;

impl Crawler for BikeCrawler {
    type Output = serde_json::Value;

    fn handle(&self, this: &Document) -> larascraper::Result<Self::Output> {
        Ok(json!({
            "name":  this.filter("h1").text(""),
            "price": this.filter(".price").text(""),
            "url":   this.filter("a.buy").attr("href"),
        }))
    }
}
```

### The node API

`filter()` returns `Nodes`, the equivalent of a Symfony `DomCrawler` that holds nodes. The reading methods work on the first node, as they do in Symfony:

| Method | Returns |
|---|---|
| `count()`, `is_empty()` | How many nodes there are. |
| `text(default)` | The text of the first node, with the whitespace collapsed, or `default` when there is none. `try_text()` gives an `Option`. |
| `inner_text(default)` | The text directly inside the first node, without its children's. |
| `html(default)`, `outer_html()` | The markup inside the first node, or with the node itself. |
| `attr(name)` | An attribute of the first node, `None` when it has none. |
| `node_name()` | The name of the first node. |
| `filter(css)` | The nodes below these, themselves included, that match. |
| `first()`, `last()`, `eq(position)` | One node. |
| `each(\|node\| ..)`, `each_indexed(\|node, position\| ..)` | Run a callback on every node, each as a list of its own, and collect what it returns. |
| `reduce(\|node, position\| keep)` | The nodes the callback keeps. |
| `children()`, `parents()`, `closest(css)` | Walk the tree. |
| `extract(&["_text", "href"])` | For each node, the values of the attributes asked for. |

The HTML is parsed by html5ever, so broken markup is read the way a browser reads it: unclosed tags, stray brackets, a document with no `<html>` at all. A page that is not UTF-8 is decoded from the charset in its `Content-Type`, then its `<meta>`, then its bytes.

### Signalling a content failure

A 200 response can still be a captcha wall, a block page, or an empty result set. When a Crawler notices the page did not yield what it needed, it returns a `ScrapeException` whose message is the error code:

```rust
use larascraper::ScrapeException;

fn handle(&self, this: &Document) -> larascraper::Result<serde_json::Value> {
    if this.filter("h1.product-title").count() == 0 {
        return Err(ScrapeException::new("no_product").into());   // captcha / wrong layout / gone
    }

    Ok(json!({ "name": this.filter("h1.product-title").text("") }))
}
```

The `crawl(BikeCrawler::class()).run()` terminal **catches** that `ScrapeException` and folds it into a `ScraperResponse` with `success == false` and `error == Some("no_product")`. It does not bubble out of `run()`; the caller branches on `result.success` (see [Handling failures](#handling-failures-requestexception)).

You can drive the same Crawler against a document directly, which is handy in tests. The standard entry is `run(input)`, consistent with `Scraper::run()` and `Spider::run()`:

```rust
let data = BikeCrawler::run(html)?;   // standard entry: create + parse

// XML input, filtered as XML:
let items = FeedCrawler::run(xml)?;

// Multi-part input read through raw():
let data = SplitCrawler::run([("meta", meta_xml), ("body", body_html)])?;
```

`create(input).parse()` still works: `parse()` is kept as an alias of `run()`.

## The ScraperResponse

`run()` (and `with(...).run()`) always returns a `ScraperResponse`, a small value object with exactly three fields:

| Property | Description |
|---|---|
| `result.data` | What the scrape produced, as an `Option`: a Crawler's parsed data, the value you built in `handle()`, or the raw HTML for a bare `run()`. |
| `result.success` | `true` when the scrape succeeded at the **content** level. |
| `result.error` | A scrape-level error code (`"captcha"`, `"no_results"`, ...) when `success` is `false`, otherwise `None`. It is never an HTTP status. |

### What `handle()` returns

`handle()` returns a `ScraperResponse`, and `run()` passes it through. There are four ways to build one:

- **a crawl or fetch terminal** (`crawl(BikeCrawler::class()).run()`, `scrape(url).run()`) passes through unchanged.
- **`this.ok(data)`** is a successful response carrying `data`. `ScraperResponse::new(data)` is the same.
- **`this.fail("no_results")`** produces a failed response with that code. `this.fail_with("no_results", data)` keeps data alongside the failure.
- **returning a `ScrapeException`** (`Err(ScrapeException::new("no_results").into())`) from `handle()` or from anything it calls is caught and folded into that same failed response. It behaves exactly like `fail()`, for failures raised deep in nested code.

```rust
use larascraper::{Context, Scraper, ScraperResponse};

#[derive(Default)]
pub struct LawScraper;

#[async_trait]
impl Scraper for LawScraper {
    type Input = String;
    type Output = String;

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
        let text = this.scrape(&url).capture().file().await?.text().await?;

        if text.trim().is_empty() {
            return Ok(this.fail("no_text"));   // success = false, error = "no_text"
        }

        Ok(this.ok(text))                      // success = true, data = Some(text)
    }
}
```

### Where the HTTP facts live

The `ScraperResponse` deliberately does **not** carry HTTP facts (status, cookies, the raw html, a captured binary). Those belong to the request layer, exposed inside `handle()` as **`this.request()`**, a `RequestResponse`:

```rust
async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<serde_json::Value>> {
    let data = this.scrape(&url).crawl(BikeCrawler::class()).run().await?.data;

    // HTTP-level facts of the last fetch, if you need them:
    let request = this.request().expect("a fetch happened");
    let status = request.status;       // 200
    let cookies = request.cookies;     // { "session": "..." }

    Ok(this.ok(json!({ "data": data, "status": status })))
}
```

`this.request()` is `None` until the first fetch. A `RequestResponse` has `status`, `error`, `html`, `file`, `content_type`, `cookies` and `diagnostics`. It is the internal HTTP result; `success` and `error` on the `ScraperResponse` are the scraper's own content judgement (a `status` of 200 can still be `success == false, error == "captcha"`). If you need any HTTP fact on the way out, fold it into `data`.

## Handling failures (RequestException)

There are two layers of failure, but the caller only ever matches **one** error:

- **Request-level failure** (the network was down, or a status the fetcher treats as failure survived the bounded retries) is an `Error::Request(RequestException)`. It carries the `RequestResponse`, so you can branch on `error.response().status`. This is the only error that reaches the caller for a bad response.
- **Scrape-level failure** (captcha, no results, wrong document) comes back as `success == false` + `error`, **not** as an `Err`. It is produced by `this.fail("code")`, or by a `ScrapeException` returned inside a Crawler or `handle()` (both are caught and folded into the response).

So the calling code looks like this:

```rust
match BikeScraper::run(url).await {
    Ok(result) if result.success => {
        let bike = result.data;
    }
    Ok(result) => {
        // content failure: result.error is "captcha" / "no_results" / ...
    }
    Err(Error::Request(error)) => {
        // request layer only -> retry on 503, skip on 404, ...
        report(format!("HTTP {}: {}", error.response().status, error));
    }
    Err(error) => return Err(error.into()),
}
```

Content failure is data (not an error) because it is an *expected* outcome of scraping: pages block and layouts change, so you branch on `result.success`. A genuine transport failure is the exceptional case, and that is the one `RequestException` you match. The other variants of `larascraper::Error` are `Throttled` (the target was too busy, see [throttling](#throttling-and-proxy-lockout)), `Logic` (you asked a driver for something it cannot do) and `Other` (the cache, a process).

## Passing parameters (run / with / make)

Three static entry points reach the same instance, mirroring `laractions` so the two packages feel identical.

**`run(params)`** sends its argument to **`handle()`**. It is the `Input` type of the scraper, so a scraper with several parameters declares a tuple, and anything that converts into it works:

```rust
BikeScraper::run("https://shop.com/bikes/4").await?;           // Input = String

SearchScraper::run(("zelda".to_owned(), 2)).await?;            // Input = (String, u32)

PriceApiScraper::run(vec![1, 2, 3]).await?;                    // Input = Vec<u32>
```

**`with(configure)`** changes the scraper's **settings** (driver, tries, timeout, proxy, headers, ...), returns a chainable wrapper, then you call `run()`. The closure receives what the scraper declares and returns what to use:

```rust
BikeScraper::with(|settings| settings.driver("http").tries(5)).run(url).await?;
```

**`make()`** builds the instance. The default is `Default::default()`; override it in your `impl Scraper` when the scraper needs more:

```rust
fn make() -> Self {
    Self { client: shared_client() }
}
```

`run()` always goes through `make()`, so a scraper's dependencies are built for you. To keep a configured instance around, `BikeScraper::with(...)` returns a `PendingScraper` you can run as often as you like.

## Configuration

You tune a scraper in three interchangeable places: in its **`settings()`** (best for a reusable scraper), on the **fetch chain** inside `handle()` (per request), or with **`with(...)`** for a one-off override.

In `settings()`, which is where the PHP class properties go:

```rust
use larascraper::Settings;

#[derive(Default)]
pub struct BikeScraper;

#[async_trait]
impl Scraper for BikeScraper {
    // ...

    fn settings(&self) -> Settings {
        Settings::new()
            .driver("browser")
            .timeout(10_000)                                    // ms
            .tries(5)                                           // attempts
            .retry_delay(10)                                    // seconds between attempts
            .headers([("Accept-Language", "en")])
            .proxy("200.20.14.84:40200")
            .proxy_user("username")
            .proxy_pass("password")
    }
}
```

The methods are the PHP property names in snake case, and the defaults are the PHP defaults: `browser`, 20000 ms, 3 tries, 15 seconds.

Or on the chain, per request:

```rust
async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
    this.scrape(&url)
        .proxy_with("200.20.14.84:40200", "username", "password")
        .timeout(10_000)
        .headers([("Accept-Language", "en")])
        .retry(3, 5)
        .crawl(BikeCrawler::class())
        .run()
        .await
}
```

### Proxy

With or without authentication:

```rust
.proxy("200.20.14.84:40200")
.proxy_with("200.20.14.84:40200", "username", "password")   // with auth
```

The settings equivalent is `proxy`, `proxy_user` and `proxy_pass`. `http`, `https` and, with the reqwest `socks` feature enabled in your application, `socks5` proxies work on the `http` driver; the browser driver passes the address to Chrome.

#### A pool of proxies

Set several in the configuration. A random one is picked per request, so a site that blocks one address does not block every scrape:

```rust
// src/app.rs
use larascraper::{LarascraperConfig, Proxy};

.with_config(|config, _| {
    config.section_mut::<LarascraperConfig>().proxies = vec![
        "203.0.113.10:8080".into(),
        "http://user:secret@203.0.113.11:8080".into(),
        "socks5://203.0.113.12:1080".into(),
        Proxy::new("203.0.113.13:8080").auth("user", "secret"),
    ];
})
```

Entries may be plain strings or `Proxy` values, whichever reads better: mix them freely. Credentials written inline are split out of the URL before use, because Chrome ignores them in `--proxy-server` and the browser runner has to pass them to `page.authenticate()` instead. Special characters in credentials should be percent-encoded (`p:w` becomes `p%3Aw`).

An explicit `proxy()` call, or the `proxy` setting, always wins over the list. Leave `proxies` empty to go out directly.

### Throttling and proxy lockout

Sites that dislike being scraped rarely say so politely: they answer `403` and stop serving that IP for a while. Two things keep a scraper welcome, and both are configured together, per **throttle key**:

```rust
use larascraper::ThrottlePolicy;

.with_config(|config, _| {
    config.section_mut::<LarascraperConfig>().throttle.insert(
        "cendoj.search".into(),
        ThrottlePolicy {
            interval: 10,     // seconds between requests, across all processes
            lock_base: 120,   // first lockout after an address is refused
            lock_max: 3600,   // ceiling; each further refusal doubles the wait
            max_wait: 30,     // give up rather than queue longer (0 = no limit)
        },
    );
})
```

A scraper declares its key in its settings:

```rust
fn settings(&self) -> Settings {
    Settings::new().throttle_key("cendoj.search")
}
```

**Pacing.** Requests sharing a key are spaced `interval` seconds apart, across every process that makes them. A queue worker, a web request and a console command share one schedule instead of each keeping its own, so parallel work does not turn into a burst.

Each request **reserves its turn before waiting**, rather than reading when the last one went out and waiting on that. The difference matters exactly when it is needed most: three workers waking at the same instant read the same answer, wait the same seconds, and fire together, a burst of three dressed as a paced request. Reserving gives them three different departure times, which they then wait out in parallel.

Reserving means a busy target grows a queue, and `max_wait` bounds it: a turn further away than that fails with `Error::Throttled` instead of parking the worker, and the turn is left for whoever comes next. Left at `0` (the default) nothing is ever refused. Match it where a scraper distinguishes "the site said no" from "we never asked": reporting a queue as an empty result set is how a network problem gets read as a fact about the world.

**Lockout.** When an exit is refused (`403` or `429`), it stops being used for that key for `lock_base` seconds, and the next attempt goes out through another one. Refused again while still remembered, it waits double, up to `lock_max`. The moment it succeeds, the escalation is forgotten: an address that recovers should not carry the penalty of a bad afternoon. Requests made with no proxy are an exit like any other and are locked out under the label `direct`.

Because a lockout is about the address rather than the request, a `403` is only retried while some other exit is still free; with all of them locked out the fetch fails instead of hammering the one that just refused. That retry also skips the `retry()` delay: waiting is for a target that might recover in a moment, and a refusal is not that. The pacing interval still applies.

Keys are deliberately **not hosts**. The same domain can serve a listing happily while refusing a download endpoint, and a lockout earned by the second should not stop the first. Scrapers that should share a budget simply share a key. Without a `throttle_key` the URL host is used, which is only a sane default: prefer naming the key. Keys with no entry in `throttle` are not paced at all.

State lives in one cache entry per key (`larascraper:throttle:{key}`) using Laravel Rust's default cache store, which is what makes it shared between processes: with the `memory` or `file` store it is per-machine, and a shared store (Redis, the database) extends it across servers. Nothing needs sweeping: the entry expires on its own once the last lockout has elapsed. The time it reads is the application's clock, so a test can move it with `app.travel(..)`.

The state can be inspected or cleared directly:

```rust
use larascraper::Throttle;

let throttle = Throttle::new("cendoj.search");

throttle.locked_out().await?;                       // ["203.0.113.10:8080", "direct"]
throttle.available("203.0.113.11:8080").await?;     // true
throttle.next_free_in(&labels).await?;              // seconds until the first one frees up
throttle.forget().await?;                           // wipe pacing and lockouts for this key
```

### Timeout

Milliseconds; 20000 by default:

```rust
.timeout(10_000)
```

### Headers

```rust
.headers([
    ("Accept-Language", "en"),
    ("X-Custom-Header", "Hello"),
])
```

### User agent

On the `browser` driver you normally set nothing. The user agent is **asked of the Chrome that just launched** and the one word that gives headless away is dropped:

```
Mozilla/5.0 (X11; Linux x86_64) … HeadlessChrome/148.0.0.0 Safari/537.36   <- what it is
Mozilla/5.0 (X11; Linux x86_64) … Chrome/148.0.0.0 Safari/537.36           <- what it says
```

Version and platform stay true, which is the point. Client Hints (`Sec-CH-UA`, `navigator.userAgentData`) are filled in by the real Chrome and cannot be talked out of it, so **a made-up user agent is a louder signal than an honest headless one**: a browser that claims one version while emitting another is contradicting itself, and a real one never does. The build number needs no faking either: Chrome froze it at `0.0.0` years ago, so `Chrome/148.0.0.0` is character for character what a real Chrome 148 sends. It costs one CDP call, so it is asked every time rather than cached; a cache would go stale on the next Chrome upgrade and put the mismatch straight back.

Override it when you actually mean to, asking for the mobile version of a site, say, with the setting or the chain method:

```rust
Settings::new().user_agent("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) …")

.user_agent("Mozilla/5.0 (iPhone; …)")   // per fetch
.user_agent(None)                        // hand the question back to Chrome
```

A `User-Agent` written into `headers()` outranks both, on either driver: writing one by hand is the more deliberate act. On the browser driver it is applied through the same call as `user_agent()` rather than sent as an extra header, which is the only way it takes effect at all: once Chrome has a user-agent override, an extra header for it is ignored. Every other header is sent untouched.

#### The `http` driver has nobody to ask

No browser launches, so there is nothing to derive from and the default has to be written out. It lives in the configuration, not in the code, so you can bump it without waiting for a release, because unlike the derived one, **it ages**:

```rust
config.section_mut::<LarascraperConfig>().http_user_agent = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) …Chrome/148.0.0.0…".into();
```

A missing key falls back to `HttpRunner::DEFAULT_USER_AGENT`. **An empty string claims nothing**, and that is not neutral: the HTTP client then introduces the request with its own name, announcing that a script is calling. It is the one line back to the behaviour before this option existed.

**The `browser` driver ignores this key**, deliberately. It asks Chrome. Letting a string from the configuration override that would put back the exact bug it replaced: a user agent naming one version while Client Hints emit another. To claim something on the browser driver, use the `user_agent` setting or `user_agent()`, which are per-scraper decisions rather than a global one.

Precedence, in full:

| | `browser` | `http` |
|---|---|---|
| `.headers([("User-Agent", …)])` | 1st | 1st |
| `Settings::headers` | 1st | 1st |
| `.user_agent("…")` | 2nd | 2nd |
| `with(\|s\| s.user_agent("…"))` | 3rd | 3rd |
| `Settings::user_agent` | 4th | 4th |
| `http_user_agent` configuration | ignored | 5th |
| nothing set | asked of Chrome | `HttpRunner::DEFAULT_USER_AGENT` |

### Retries

The number of attempts and the delay (seconds) between them. The chain method is `retry()`; the settings are `tries` (default 3) and `retry_delay` (default 15):

```rust
.retry(3, 5)   // 3 attempts, 5s apart
```

Only the transient statuses `408`, `429`, `500`, `502`, `503` and `504` are retried; any other error fails fast (and, if it survives the retries, is a `RequestException`). A `403` is the exception to the exception: it is retried only while another proxy is free to try, since the refusal is about the address; see [Throttling and proxy lockout](#throttling-and-proxy-lockout). A request that never got a response has a status of `0`, which is not transient either.

## POST requests, body and cookies (HTTP driver)

The `http` driver can also send POST (or any verb), a request body, and cookies, useful for JSON/form APIs and session-protected endpoints. These are chain methods on `this.scrape(url)`:

```rust
async fn handle(&self, this: &Context, query: String) -> larascraper::Result<ScraperResponse<String>> {
    this.scrape("https://example.com/search.action")
        .driver("http")
        .method("POST")                                          // or .post(..)
        .body(json!({ "q": query, "page": 1 }))                  // form by default
        .as_form()                                               // or .as_json()
        .cookies_for([("JSESSIONID", session_id)], "example.com")
        .run()
        .await
}
```

For a JSON body, `post_with()` sets the verb, the body and the format in one call:

```rust
.post_with(json!({ "ids": [1, 2, 3] }), "json")     // POST + JSON body
```

| Method | Description |
|---|---|
| `.method(verb)` | Set the HTTP verb (default `GET`). |
| `.post(body)` | Shorthand: set the verb to POST, plus the body, as a form. |
| `.post_with(body, format)` | The same with the format, `"form"` or `"json"`. |
| `.body(data)` | Set the request body, a `serde_json::Value`. |
| `.as_form()` / `.as_json()` | Choose the body format (`form` is the default). |
| `.cookies(pairs)` | Send cookies as `("name", "value")` pairs to the host of the URL. |
| `.cookies_for(pairs, domain)` | The same for a cookie domain. They are only sent to that host and its subdomains. |

A form body is encoded like PHP's `http_build_query`: nested values become `a[b]=c`, lists are indexed, `null` is left out.

Any `Set-Cookie` values the server returned are on `this.request().cookies` (a name to value map), so you can capture a session from one request and reuse it on the next:

```rust
async fn handle(&self, this: &Context, _input: ()) -> larascraper::Result<ScraperResponse<Value>> {
    // Log in, then read the session cookie off the request layer.
    this.scrape(LOGIN_URL).driver("http").post(credentials()).run().await?;

    let session = this.request().and_then(|request| request.cookies.get("JSESSIONID").cloned());

    // Reuse it on the protected endpoint.
    this.scrape(DATA_URL)
        .driver("http")
        .cookies_for([("JSESSIONID", session.unwrap_or_default())], "example.com")
        .crawl(DataCrawler::class())
        .run()
        .await
}
```

> These are **request options**, not page actions, so they're available on the `http` driver. The `browser` driver fails if you set `method()`, a body or cookies; it navigates as a real browser instead.

## Interacting with the page (actions)

Sometimes the content you need only appears after interacting with the page: accepting a cookie banner, filling and submitting a form, paginating, expanding a "show more" section or scrolling to trigger lazy loading.

You can chain **actions** on the fetch chain before the terminal. They are sent to Puppeteer and executed **in order, in a single browser session**, right after navigation and before the final HTML is captured. The waits happen inside Node (where the page is alive), so timing works naturally:

```rust
use larascraper::BuildsActions;

async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
    this.scrape(&url)
        .click("#accept-cookies")
        .type_text("#search", "zelda")
        .press_with("Enter", true)                  // submit + wait for the new page
        .wait_for_selector(".results")
        .scroll_to_bottom()                          // trigger lazy loading
        .wait(800)
        .crawl(ResultsCrawler::class())              // parse the final HTML
        .run()
        .await
}
```

The actions are the methods of the `BuildsActions` trait, so import it.

### Available actions

PHP's optional arguments become a second method with a `_with` suffix, the plain method taking the defaults.

| Method | Description |
|---|---|
| `.click(selector)` | Click an element (waits for it first). |
| `.click_with(selector, true)` / `.click_and_wait(selector)` | Click that triggers a page load, and wait for it. |
| `.type_text(selector, text)` | Type text into an input (waits for it first). `type` is a keyword, so it is `type_text`. |
| `.select(selector, value)` | Choose an option (by value) in a `<select>`. Pass a **list** of values to select several at once on a `<select multiple>`, e.g. `.select("#organo", ["11", "12", "13"])`; they are applied in a single call so earlier values are not deselected. A string selects one option. |
| `.set_value(selector, value)` | Set an element's value directly, firing `input` + `change` events. For hidden inputs populated by a custom widget (multiselects backed by an `<input type="hidden">`), or fields `type_text()`/`select()` can't reach. |
| `.check(selector)` / `.uncheck(selector)` | Tick / untick every matching checkbox, firing a bubbling `change` event. Works on widget-backed checkboxes hidden in a collapsed dropdown (e.g. bootstrap-multiselect) where a native `click()` can't reach them. Already-in-state boxes are left alone; a no-match is a silent no-op. |
| `.hover(selector)` | Hover over an element. |
| `.press(key)` / `.press_with(key, true)` | Press a key (`Enter`, `Tab`, `Escape`...). Pass `true` when it submits a form. |
| `.wait_for_selector(selector)` / `.wait_for_selector_with(selector, options)` | Wait until an element appears (lazy/JS content). Pass a **list** of selectors to wait for **any** of them (grouped into one comma selector), e.g. `.wait_for_selector([".results", ".no-results"])`, so the wait resolves on whichever lands first. `WaitOptions::new().optional()` treats a timeout as a valid outcome (the element may legitimately never appear, e.g. an empty result set) so the run continues instead of failing; `.timeout(ms)` overrides the global timeout for this one wait. |
| `.wait_for_navigation()` | Wait for a navigation to finish. |
| `.wait(ms)` | Wait a fixed number of milliseconds. |
| `.scroll("bottom"\|"top")` / `.scroll_to_bottom()` | Scroll the page (infinite scroll / lazy load). |
| `.visit(url)` / `.visit_with(url, wait_until)` | Navigate to a URL mid-flow (resolved against the current page). Handy at the start of a `repeat_until()` body to return to a viewer page so each attempt starts from fresh server state. |
| `.goto_attr(selector)` / `.goto_attr_with(selector, attr, wait_until)` | Navigate to the URL held in an element's attribute, `href` by default, e.g. an `<object data="...">` / `<embed src="...">` PDF viewer where the next URL lives in an attribute, not a link. |
| `.reload()` / `.reload_with(wait_until)` | Reload the current page (e.g. to regenerate a captcha image before solving it). |

> **`wait_until` on navigation actions.** `visit_with()`, `goto_attr_with()` and `reload_with()` accept a Puppeteer wait condition. The default `networkidle2` is right for most pages, but some servers keep connections open and **never reach network idle**; there `networkidle2` would burn the whole timeout. For those, pass `"domcontentloaded"` and rely on a following `wait_for_selector()` as the real "content is ready" signal: `.visit_with(url, "domcontentloaded").wait_for_selector(".results")`.

If an action fails (for example a selector that never appears within the timeout), the fetch fails, which is a `RequestException` after the retries, just like an HTTP error.

> **Not every wait should be fatal.** `wait_for_selector_with(sel, WaitOptions::new().optional())` is the escape hatch: a timeout is swallowed and the run continues, for elements that legitimately may never appear (an empty result set, an optional banner). Keep it short with `.timeout(ms)` so an absent element does not burn the whole global timeout. To wait for whichever of several outcomes lands first (results OR a "no results" marker), pass a list: `.wait_for_selector([".results", ".no-results"])`. An empty selector, or a list with nothing in it, panics: it is a mistake in the code, not in the page.

> **Tip:** for a click or key press that loads a new page, use `click_and_wait()` (or `press_with(key, true)`) rather than a separate `wait_for_navigation()` call. That arms the wait *before* the click, avoiding a race where the navigation finishes before the wait starts.

Every selector is a plain **CSS selector** passed to Puppeteer, so anything CSS supports works: id (`#id`), class (`.class`), and **attribute selectors** including `name`:

```rust
.type_text("[name=email]", "me@example.com")      // by name attribute
.type_text("input[name=captcha]", &code)          // tag + name
.click("[name=submit]")
.select("[name=lang]", "en")                      // a <select name="lang">
```

`[name=x]`, `[name="x"]` and `input[name=x]` all work, as do `[data-id=5]`, `[type=submit]`, etc.

## Conditional flow (when / repeat_until)

The action chain is a little **query builder for the page**: besides the linear actions above, you can branch and loop. The condition is evaluated by Puppeteer against the *live* page at runtime. Rust isn't inside the browser, so you describe *what* to check with the `Condition` helper, and Node does the checking.

**`when()`** runs a branch only if a condition holds. The closure receives a sub-builder (`b`) you chain actions on and return, like Laravel's `$query->when($cond, fn ($q) => ...)`:

```rust
use larascraper::Condition;

async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
    this.scrape(&url)
        .when(
            Condition::selector_exists("#cookie-banner"),
            |b| b.click("#accept-cookies"),     // only if the banner is there
        )
        .crawl(ProductCrawler::class())
        .run()
        .await
}
```

The `else` branch is optional (and rarely needed; usually you just continue the main chain afterwards), and is `when_else()`:

```rust
.when_else(
    Condition::text_contains("No results", ".notice"),
    |b| b.click("#clear-filters"),            // then
    |b| b.wait_for_selector(".product"),      // else
)
```

**`repeat_until()`** repeats a branch until a condition holds, for "retry until it works" flows like solving a captcha or paginating. **It is always bounded**: `max` defaults to 5 and is clamped to at least 1 (there is no unbounded mode), and `delay` throttles the time between iterations so you don't hammer a server. `repeat_until_with()` takes both:

```rust
.repeat_until_with(
    Condition::selector_missing("#captcha-img"),   // stop once the captcha is gone
    |b| b
        .solve_captcha("#captcha-img", "#captcha-input")
        .click_and_wait("#verify"),
    6,                                             // max attempts
    1500,                                          // wait 1.5s between attempts
)
```

> **A failed attempt is not a failed run.** If a `repeat_until()` body fails mid-iteration (a transient page where an expected element is missing, a `goto_attr()` that finds no PDF this pass), that counts as one failed attempt: the loop re-checks the condition and retries on the next pass, bounded by `max`, instead of aborting the whole fetch. Only when every attempt is exhausted *and* the condition still never holds is the last error surfaced. This makes loops that navigate to a freshly regenerated page each pass (a new captcha image, a re-issued session) resilient to a single bad iteration.

### Conditions

Build conditions with the `Condition` helper (each returns the data the Node runner evaluates):

| Condition | True when... |
|---|---|
| `Condition::selector_exists(selector)` | an element matching the selector exists |
| `Condition::selector_missing(selector)` | no element matching the selector exists |
| `Condition::text_contains(text, selector)` | the text is found (in `selector`, or in the whole page with `None`) |
| `Condition::url_contains(text)` | the current URL contains the substring |
| `Condition::captured()` | a file/binary has been captured (pair with `capture()` in a loop) |

## Solving simple captchas

For simple **image (text) captchas**, `solve_captcha()` screenshots the captcha image, reads it with OCR, and types the answer into an input. The OCR packages (`tesseract.js`, `jimp`) are **optional**; install them with `larascraper:install --captcha`. If they are missing, the fetch fails with a clear message pointing you to that command.

```rust
async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
    this.scrape(&url)
        .solve_captcha_with("#captcha-img", "#captcha-input", json!({
            "whitelist": "abcdefghijklmnopqrstuvwxyz0123456789",   // allowed characters
            "psm": 8,                                              // tesseract page-seg mode
            "threshold": 150,                                      // binarization threshold
            // "crop", "scale", "contrast", "lang" are also accepted
        }))
        .click_and_wait("#submit")
        .crawl(ResultCrawler::class())
        .run()
        .await
}
```

`solve_captcha(image, input)` without options uses the defaults. Because OCR isn't perfect, pair it with `repeat_until()` to retry until the captcha is accepted (see above).

### OpenAI vision solver

Distorted captchas that tesseract struggles with are usually read in a single attempt by an OpenAI vision model. Set `"solver": "vision"` to screenshot the captcha and send it to OpenAI instead of running OCR. It needs no extra Node packages (it uses `fetch`), but each solve is an OpenAI API call (per-call cost). The API key comes from the `apiKey` option or the `OPENAI_API_KEY` env var; the model defaults to `gpt-4o-mini`:

```rust
this.scrape(&url)
    .solve_captcha_with("#captcha-img", "#captcha-input", json!({
        "solver": "vision",
        "apiKey": "...",              // or set OPENAI_API_KEY in the environment
        "model": "gpt-4o-mini",       // default; any vision-capable model works
        // "strip": false,            // keep punctuation in the answer (default strips it)
    }))
    .click_and_wait("#submit")
    .crawl(ResultCrawler::class())
    .run()
    .await
```

The default solver stays `ocr` (tesseract); `vision` is opt-in per call. A transient OpenAI error (a `429` rate limit or a `5xx` server error) yields an empty answer rather than failing, so a surrounding `repeat_until()` simply retries the captcha; a bad key or a `4xx` request surfaces as an error.

> **Scope:** this handles captchas where you read text and type it. It does **not** solve reCAPTCHA/hCaptcha image grids; those need a different approach.

## Downloading files

When the response is a **file** (a PDF, a ZIP), you grab it in the chain with `capture()` and end with the **`file()`** terminal, which runs the fetch and returns a `CapturedFile`:

### From a click or link

```rust
#[derive(Default)]
pub struct ReportScraper;

#[async_trait]
impl Scraper for ReportScraper {
    type Input = String;
    type Output = usize;

    async fn handle(&self, this: &Context, page_url: String) -> larascraper::Result<ScraperResponse<usize>> {
        let file = this
            .scrape(&page_url)
            .click("a.download-pdf")
            .capture_with("application/pdf")   // grab the response the click triggers
            .file()                            // run the chain, return the CapturedFile
            .await?;

        file.save("storage/app/report.pdf")?;

        Ok(this.ok(file.size()))
    }
}
```

`capture_with(expect)` records the file-like responses the page produces and keeps the one matching `expect` (a content-type substring like `application/pdf`; PDFs also match by their `%PDF` magic bytes). `capture()` with no argument takes the first file-like response, and `CaptureOptions::new().expect("application/pdf").timeout(9000)` also sets how long to wait for it. The `file()` terminal returns the captured `CapturedFile`, or fails with a `no_file` scrape failure (a `ScrapeException` folded into `success == false`) when nothing was captured. Pair `capture()` with `repeat_until(Condition::captured(), ...)` to retry. It captures files that **render inline** (the browser's PDF viewer); a forced download (`Content-Disposition: attachment`) is not captured.

### From a form

When the file only comes back from **submitting a form** (hidden fields, tokens, a session), submit it and capture the response:

```rust
.submit("form").capture_with("application/pdf").file().await?
```

`submit_with(selector, SubmitOptions::new().into("#results"))` renders an HTML response into a container so a crawler can read it, and `SubmitOptions::new().native()` fires the form's own submit event so the page does everything itself.

> `submit()` + `capture()` is the composable pattern. The old one-call `submit_and_capture()` is **deprecated**; prefer `submit()` + `capture()`.

### From a direct URL

If the file lives at a plain URL, you do not need the browser: the `http` driver downloads it directly. A **binary** response (a PDF, a ZIP, an image...) is exposed through the same `file()` terminal (and on `this.request().file`); text responses (HTML, JSON, XML) still arrive as the response html.

```rust
#[derive(Default)]
pub struct LawScraper;

#[async_trait]
impl Scraper for LawScraper {
    type Input = String;
    type Output = String;

    fn settings(&self) -> Settings {
        Settings::new().driver("http")
    }

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
        Ok(this.ok(this.scrape(&url).file().await?.text().await?))
    }
}

let text = LawScraper::run("https://example.com/law.pdf").await?.data;
```

### Behind a captcha

Wrap the capture in `repeat_until(Condition::captured(), ...)` and solve the captcha first. Guard `solve_captcha()` with `when()` so a page without a captcha does not break the loop, and re-navigate each attempt (with `visit()` + `goto_attr()`) if the site regenerates the captcha:

```rust
use larascraper::Condition;

let viewer = viewer_url.clone();

let file = this
    .scrape(&viewer_url)
    .repeat_until_with(
        Condition::captured(),
        move |b| {
            b.visit(&viewer)                                                  // fresh state each try
                .goto_attr_with("object[type*=\"pdf\"], embed[type*=\"pdf\"]", "data", "networkidle2")
                .when(Condition::selector_exists("img[src*=\"captcha\"]"), |c| {
                    c.solve_captcha("img[src*=\"captcha\"]", "input[name=captcha]")
                })
                .submit("form")
                .capture_with("application/pdf")
        },
        8,
        400,
    )
    .file()
    .await?;
```

`Condition::captured()` is true as soon as a file is grabbed, so the loop stops on success and gives up after `max` attempts.

## Reading a captured PDF (text / vision)

Once you have a `CapturedFile` from the `file()` terminal, read its text with `text()` (the PDF's text layer, free) and `vision()` (OCR, for scanned pages):

```rust
async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
    let file = this.scrape(&url).click("a.pdf").capture().file().await?;

    let mut text = file.text().await?;                 // text layer (gs)

    if text.is_empty() {                               // scanned PDF? fall back to OCR
        text = file.vision().await?;
    }

    Ok(if text.is_empty() { this.fail("no_text") } else { this.ok(text) })
}
```

The `CapturedFile` API:

- **`file.text()`** reads the PDF's existing text layer with ghostscript. No OCR, fast, free. `file.text_with(engine)` picks the engine: `gs` (ghostscript) or `poppler` (pdftotext). Returns `""` for a scanned PDF (no text layer), so you can fall back to vision.
- **`file.vision()`** rasterizes each page to an image and reads it with a vision model, for scanned PDFs. `file.vision_with(engine)` picks `ai` or `tesseract`.
- **`file.bytes()`** / **`file.save(path)`** for the raw bytes.
- **`file.content_type()`** / **`file.size()`** for metadata.

Each engine shells out to its tool (`ghostscript`, `poppler-utils` for `pdftotext`/`pdftoppm`, `tesseract`) or, for `vision()`, calls an OpenAI-compatible endpoint; a missing tool fails with a clear message. Configure the `ai` engine with `openai_key`, `vision_model`, `vision_base_url`, `vision_max_tokens`, `vision_lang` and `vision_dpi` in the `LarascraperConfig` section, or the `OPENAI_API_KEY` env var.

> **System requirements (PDF engines).** These are OS packages, not crates, so Cargo can't install them for you; add them to your image (e.g. your Dockerfile) if you use these engines.
>
> | Feature | Binary | Install (Debian/Ubuntu) |
> |---|---|---|
> | `text()` (default `gs`) | `gs` | `apt-get install ghostscript` |
> | `text_with("poppler")` and `vision()` page rasterization | `pdftotext`, `pdftoppm` | `apt-get install poppler-utils` |
> | `vision_with("tesseract")` | `tesseract` | `apt-get install tesseract-ocr` |
>
> Note `vision()` still needs **poppler-utils**: it rasterizes each page with `pdftoppm` before sending it to the cloud vision model.

## Spiders (concurrent crawling)

A **Scraper** fetches one page. A **Spider** is the orchestrator on top: it walks a whole source (a bulletin, a paginated index, a range of ids) and drives many unit Scrapers, threading a single shared [Session](#the-shared-session-cookie-jar) through the whole run. Reach for a Spider when you are crawling *many* pages from one source and want concurrency, rate-limiting, per-item error isolation and one accumulating login/CSRF session in one place; reach for a plain Scraper when you just need one page.

A Spider is **imperative**: you implement `Spider` and write one `handle()` that drives the whole crawl. You log in at the top of `handle()`, decide the work, filter it, and fan it out with **`pool()`**, the concurrent primitive:

```rust
use larascraper::{Spider, SpiderContext};

#[derive(Default)]
pub struct GamesSpider;

#[async_trait]
impl Spider for GamesSpider {
    type Output = usize;

    fn concurrency(&self) -> usize { 20 }   // up to 20 detail pages in flight
    fn delay(&self) -> u64 { 250 }          // ms between pool waves (rate-limit)

    async fn handle(&self, this: &SpiderContext) -> larascraper::Result<usize> {
        // 1. Log in once. The shared Session captures the cookie, so every
        //    scraper the spider runs afterwards inherits the session.
        LoginScraper::with_session(this.session().clone()).run(()).await?;

        // 2. Drive a list scraper inline to discover the ids, then filter
        //    out what is already stored (incremental / resume).
        let ids: Vec<u32> = GameListScraper::run(()).await?.data.unwrap_or_default();
        let ids = filter_unseen(ids).await?;

        // 3. Fan out: run GameScraper over each id, CONCURRENTLY.
        this.pool(ids.clone(), GameScraper::class(), |data, id, response| async move {
            // Per-item collector: check success here, one bad page never aborts the crawl.
            if response.success {
                store_game(id, data).await;
            }
        })
        .await;

        Ok(ids.len())
    }
}
```

The unit Scrapers it drives are ordinary Scrapers. Each item is the scraper's `handle()` **input**, not a URL, so the scraper builds its own URL:

```rust
#[derive(Default)]
pub struct GameScraper;

#[async_trait]
impl Scraper for GameScraper {
    type Input = u32;
    type Output = Value;

    fn settings(&self) -> Settings {
        Settings::new().driver("http")   // required for concurrency (see below)
    }

    async fn handle(&self, this: &Context, id: u32) -> larascraper::Result<ScraperResponse<Value>> {
        this.scrape(&format!("https://shop.com/games/{id}"))
            .crawl(GameCrawler::class())
            .run()
            .await
    }
}
```

Run the whole crawl with the static entry point; `handle()`'s return value comes back to the caller:

```rust
let count = GamesSpider::run().await?;
```

### The members

| Member | Description |
|---|---|
| `handle(&self, this) -> Result<Output>` | **Required.** The whole orchestration: log in, decide the work, filter it, drive scrapers with `this.pool()`. Its return value is what `Spider::run()` hands back (a count, a summary, ...). |
| `fn concurrency(&self) -> usize` | Default number of scraper runs in flight per `pool()` wave. `10` by default; override per call with `pool_with(.., concurrency)`. |
| `fn delay(&self) -> u64` | Milliseconds to pause between `pool()` waves (rate-limit); `0` (default) means no pause. |
| `this.session()` | The shared [cookie jar](#the-shared-session-cookie-jar) for this run, created for you by `run()` and threaded into every scraper `pool()` drives. Hand it to a login scraper: `X::with_session(this.session().clone())`. |
| `Spider::run()` | Static entry point. Makes the spider, gives it a fresh `Session`, and returns `handle()`'s value. |
| `Spider::make()` | Build the instance without running it. Override it when the spider needs more than `Default`. |

### `pool()` in detail

```rust
pub async fn pool<S, I, F, Fut>(&self, items: I, scraper: PendingScraper<S>, collect: F)
```

`pool()` runs `scraper` over every item in `items` **concurrently** and calls `collect` once per finished item. Concretely:

- **`items`** are the per-run **inputs**, not URLs: the `Input` of the scraper, which has to be `Clone`. The scraper builds its own URL from them. `items` may be a lazy iterator, so an open-ended crawl never materializes the full list up front.
- **`scraper`** is either the scraper class (`GameScraper::class()`, made fresh per item) or a configured template from `Scraper::with(...)` (e.g. `GameScraper::with(|s| s.driver("http").tries(5))`), so its driver/proxy/settings apply to each run without sharing mutable state across items. The shared `Session` is threaded into every run.
- **`collect`** is a closure returning a future, called once per item as **`(data, item, response)`**: the scrape data, the `item` that produced it, and the verdict of the run, which is the response without its data, because the data is the first argument. Branch on `response.success` inside it.
- **`pool_with(.., concurrency)`** caps how many runs are in flight; `pool()` uses the spider's `concurrency()`.

**How the concurrency works.** Items are taken `concurrency` at a time. Each wave runs its scrapers as concurrent tasks, waits for all of them, hands their results to `collect`, and sleeps `delay` milliseconds before the next wave. Within an item, a scraper's own requests stay sequential, so a multi-step scraper (log in, then read a protected page) keeps its order; only independent items overlap.

**Per-item error isolation.** A `RequestException`, any other error, or even a panic from one item's run is turned into a failed response (`success == false`, `error` set, no data) that is **still** handed to `collect`. One bad item never aborts the crawl; you see it as `!response.success` in the collector. The retriable statuses `408`, `429`, `500`, `502`, `503`, `504` are retried by each scraper's own retry loop (`tries`, `retry_delay`), which does not block the other items.

### Where `bootSession` / `shouldVisit` / `onError` went

They are not framework hooks, they are just code you write inside `handle()`:

- **Boot the session**: run a login scraper at the top of `handle()` with `with_session(this.session().clone())` (see the example). Every later run inherits the cookie.
- **Skip already-stored work**: filter `items` *before* `pool()`, so you never fetch what you already have.
- **Handle a bad page**: check `response.success` inside `collect`; a failed run arrives there as a failed response, so a single bad page is data, not an abort.

### Concurrency and the browser

Items on the **`browser`** (Puppeteer) driver also run as concurrent tasks, but each one launches a Chromium of its own, so keep the concurrency low there. The shared session is a no-op on that driver (see below).

## The shared Session (cookie jar)

`larascraper::Session` is a small, mutable cookie jar that a whole crawl shares. One `Session` is created once and handed to every Scraper of the run (cloning it shares the jar, as passing the object does in PHP), so a login or CSRF cookie established on the first request rides along to every request that follows and the jar keeps accumulating.

Cookies are held per **host** (the request URL's host), last one wins on name collisions, so two hosts never leak into each other. It has two methods, plus `all()` to inspect it:

```rust
session.cookies_for("shop.test");                                  // { "name": "value", ... } for one host
session.store("shop.test", &BTreeMap::from([("sid".into(), "9".into())]));   // merge cookies for a host
```

A Spider creates the Session for you in `run()` and threads it into every scraper `pool()` drives, and exposes it as `this.session()` so `handle()` can hand it to a login scraper up front, so you rarely touch it directly. When you drive scrapers by hand, a Scraper is made session-aware with `with_session()` (static, mirrors `with()`) or `use_session()` (on an instance):

```rust
use larascraper::Session;

let session = Session::new();

GameScraper::with_session(session.clone()).run(first_id).await?;
GameScraper::make().use_session(session.clone()).run(next_id).await?;
```

The jar is merged **under** any explicit `cookies(...)`, so an explicit cookie always wins over the session, and it only receives `Set-Cookie` after a **successful** fetch, so a failed or 5xx response never clobbers the good session cookies later targets rely on. Cookies stay transport state: they live on `this.request().cookies` inside `handle()` and never surface on the content-only `ScraperResponse`.

> **Driver caveat: http yes, browser no.** The shared jar only works on the **`http`** driver. On the **`browser`** (Puppeteer) driver it is a documented **no-op**: each Puppeteer run is an isolated browser and that driver rejects explicit cookies, so `Runner::supports_cookies()` is false there. A Session gives session continuity for http-driver spiders, not browser-driver ones, which is why the unit Scraper in the example declares `driver("http")`.

## Commands

Install the Node dependencies the Puppeteer script needs:

```bash
cargo run -- larascraper:install
```

Options:

- `--publish` also publishes `scraper.cjs` to the project root (so you can customize it). When there is one, the browser driver runs that one.
- `--no-npm` skips the `npm install` and just prints the command to run.
- `--no-browser` skips downloading Chrome (use it when a system Chrome is provided via `PUPPETEER_EXECUTABLE_PATH`).
- `--captcha` also installs the optional OCR packages (`tesseract.js`, `jimp`) used by `solve_captcha()`. Left out by default so projects that don't solve captchas stay lean.

You can generate a scraper with:

```bash
cargo run -- make:scraper MyScraper
cargo run -- make:scraper shops/MyScraper   # in a folder
```

List all scrapers in the `src/scrapers` directory:

```bash
cargo run -- list:scrapers
```

The PHP package has no events, and neither does this one.

## Testing a scraper

Fetching goes through Laravel Rust's HTTP client, so `client::fake()` drives a scraper without touching the network: the `http` driver, retries, headers, cookies and the session all run for real against the fake.

```rust
use laravel::http::client;
use laravel::testing::prelude::*;

#[laravel::test(app = create)]
async fn it_scrapes_the_title(_app: Application) -> larascraper::Result<()> {
    let http = client::fake().with("shop.com/*", "<html><title>Hello</title></html>");

    let result = TitleScraper::run("https://shop.com/bikes/4").await?;

    assert_eq!(result.data.as_deref(), Some("Hello"));
    http.assert_sent(|request| request.url() == "https://shop.com/bikes/4");

    Ok(())
}
```

Because a `Crawler` only knows about HTML, you can also unit-test the parsing on its own against a fixture, without an application and without the network:

```rust
let data = BikeCrawler::run(include_str!("fixtures/bike.html"))?;
```

To test the retry delay, the throttle or a spider's `delay` without waiting, pause Tokio's clock with `tokio::time::pause()` (it needs `tokio`'s `test-util` feature in your dev-dependencies): every sleep in the crate goes through `laravel::task::sleep`, which follows it. The throttle reads the application's clock, which `app.freeze_time()` and `app.travel(..)` move. The PDF engines are external programs, so fake them with `laravel::process::fake()`.

`client::fake()` answers before a request reaches the transport, so it cannot show which proxy a request used. To test a proxy for real, point the scraper at a small local TCP server that plays the proxy: the crate's own tests do.

## Issues

This section contains common configuration issues.

### Using Node via NVM

If you use Node via NVM and you try to run the scraper via a scheduled task, chances are Node is not available. The runner first looks for `node` on the `PATH` and then asks a login shell (`bash -l -c "which node"`), so make sure your **bash_profile** loads NVM. Edit it with an editor like Vi, Vim or Nano:

```
nano ~/.bash_profile
```

Then make sure this is included at the top:

```
export NVM_DIR="$HOME/.nvm"
[ -s "$NVM_DIR/nvm.sh" ] && \. "$NVM_DIR/nvm.sh"  # This loads nvm
[ -s "$NVM_DIR/bash_completion" ] && \. "$NVM_DIR/bash_completion"  # This loads nvm bash_completion
```

Save the file and run:

```
source ~/.bash_profile
```

Now Node will be available for non interactive terminals and the scraping process should run successfully.

In general, it's not recommended to use NVM on production environments.

## Examples

A few complete scrapers that put the pieces together.

**1. A basic HTML scraper with a Crawler**: fetch a page, parse fields, signal a content failure:

```rust
#[derive(Default)]
pub struct BikeScraper;

#[async_trait]
impl Scraper for BikeScraper {
    type Input = String;
    type Output = Value;

    async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<Value>> {
        this.scrape(&url).crawl(BikeCrawler::class()).run().await
    }
}

#[derive(Default)]
pub struct BikeCrawler;

impl Crawler for BikeCrawler {
    type Output = Value;

    fn handle(&self, this: &Document) -> larascraper::Result<Value> {
        if this.filter("h1").count() == 0 {
            return Err(ScrapeException::new("no_product").into());
        }

        Ok(json!({
            "name": this.filter("h1").text(""),
            "price": this.filter(".price").text(""),
        }))
    }
}
```

**2. A scraper that clicks and waits** (the browser driver): accept the cookie banner, search, wait for the results.

```rust
async fn handle(&self, this: &Context, term: String) -> larascraper::Result<ScraperResponse<Vec<String>>> {
    Ok(ScraperResponse::new(
        this.scrape("https://shop.com")
            .when(Condition::selector_exists("#cookies"), |b| b.click("#cookies .accept"))
            .type_text("#search", &term)
            .press_with("Enter", true)
            .wait_for_selector([".results", ".no-results"])
            .crawl(".results .title")
            .texts()
            .await?,
    ))
}
```

**3. A feed through `filter_xml`**:

```rust
#[derive(Default)]
pub struct FeedCrawler;

impl Crawler for FeedCrawler {
    type Output = Vec<(String, String)>;

    fn handle(&self, this: &Document) -> larascraper::Result<Self::Output> {
        Ok(this
            .filter_xml("item")
            .each(|item| (item.filter("title").text(""), item.filter("link").text(""))))
    }
}
```

**4. A PDF behind a download link**, with a text-layer-first, OCR-second reading:

```rust
async fn handle(&self, this: &Context, url: String) -> larascraper::Result<ScraperResponse<String>> {
    let file = this.scrape(&url).click("a.pdf").capture().file().await?;
    let mut text = file.text().await?;

    if text.is_empty() {
        text = file.vision_with("tesseract").await?;
    }

    Ok(if text.is_empty() { this.fail("no_text") } else { this.ok(text) })
}
```

## Differences from the PHP package

Rust has no reflection, no named arguments and no default values, and a scraper's types are checked at compile time. The names stay the PHP ones, in snake case; here is everything that had to change.

- **A scraper is typed.** `handle(&self, this, input)` receives the parameters as one `Input` (a tuple for several) and produces an `Output`, so there is no reflection mapping positional, named or array arguments, and `run()` takes the `Input`. `this` is the `$this` of PHP: `this.scrape()`, `this.request()`, `this.fail()`, `this.ok()`. `handle()` always returns a `ScraperResponse`; a raw value is `this.ok(value)`.
- **The class properties are `Settings`.** A scraper returns them from `settings()`, with the PHP property names in snake case and the PHP defaults. `with(...)` takes a closure over them (`with(|s| s.driver("http").tries(5))`) instead of named arguments, and the wrapper it returns has `with()`, `use_session()`, `run()` and `handle_to_response()`, not the forwarded fluent setters. `useSession()` on an instance consumes it and returns the wrapper.
- **`X::class` is `X::class()`**, for crawlers (`crawl(BikeCrawler::class())`) and for scrapers (`pool(.., GameScraper::class(), ..)`).
- **`crawl()` is two types, not one.** A class target has `run()`, a selector target has `text()` and `texts()`. PHP throws a `LogicException` for `crawl(selector)->run()`; here it does not compile.
- **Optional arguments are a second method**, with a `_with` suffix: `click_with`, `press_with`, `wait_for_selector_with`, `capture_with`, `submit_with`, `goto_attr_with`, `reload_with`, `visit_with`, `repeat_until_with`, `solve_captcha_with`, `post_with`, `proxy_with`, `cookies_for`, `text_with`, `vision_with`. `when()` with an else branch is `when_else()`. `type` is a keyword, so the action is `type_text`. Options are small builders (`WaitOptions`, `CaptureOptions`, `SubmitOptions`) or JSON for `solve_captcha_with`.
- **Selectors are CSS only, and the crawler reads through `scraper`.** Symfony's `DomCrawler` maps onto the `scraper` crate: CSS selectors over html5ever, which reads broken markup like a browser. There is no XPath: no maintained Rust XPath crate was worth the dependency, and CSS covers what a scraper writes. `filterXPath()` is not ported. `Nodes` has the subset listed [above](#the-node-api); `each()` passes the node only, `each_indexed()` adds the position. A selector inside a node can match ancestors outside it, like `querySelectorAll`.
- **XML is parsed by `roxmltree`, and matched by a small selector engine of the crate's own**, because an HTML parser turns `<link>` into a void element and CDATA into a comment. It supports types, `*`, ids, classes, attribute tests, the four combinators, `,`, `:first-child`, `:last-child`, `:only-child`, `:empty`, `:nth-child()`, `:not()` and namespaces as `prefix|name`. Names match without their namespace, which is more lenient than Symfony's XPath. A document that is not well formed yields no nodes.
- **`filter()` and `html()` panic on misuse**, where PHP throws: a non-string input, or an invalid selector. The `try_` versions return the error. `wait_for_selector("")` panics too.
- **Charsets.** The page is decoded when it is fetched, from a byte order mark, the `Content-Type` header, a `<meta>` declaration, and then the bytes (UTF-8 when valid, otherwise Latin-1). PHP ignores the header and reads the `<meta>` first.
- **Errors are one enum.** `larascraper::Error` has `Request(RequestException)`, `Scrape(ScrapeException)`, `Throttled(ThrottledException)`, `Logic` and `Other`, where PHP has exceptions. A `ScrapeException` is folded into a failed response as in PHP. `LogicException` and `InvalidArgumentException` are `Logic`, and an unknown driver is reported when the request is made, so the chain stays fluent.
- **Runners take a request, not setters.** `Runner` has `supports_cookies()`, `validate()` and `run(&RunnerRequest)`, where PHP configures a runner through fluent setters and has `on($url)`. Register a custom one with `Settings::driver_runner(name, runner)` and pick it with `driver(name)`. `run()` returns a `Result`, and an `Err` is retried like any other failure, as a thrown exception is in PHP.
- **The browser driver is the same Node script.** There is no headless browser crate worth putting in a scraper toolkit, so the runner spawns `node scraper.cjs` with the same arguments and reads the same JSON, through `laravel::process`. The script is embedded in the crate and written to `storage/larascraper/`, unless the project root has a `scraper.cjs` (`larascraper:install --publish`), which then wins. PHP always runs its own copy.
- **Spiders have no fibers.** `pool()` runs each wave of items as concurrent tasks and waits for the whole wave, instead of overlapping single requests in `Http::pool()` waves, so a multi-step item finishes before the next wave starts. Retries are each scraper's own loop. Items are typed (`Input: Clone`), `pool()` takes a `PendingScraper`, `collect` is a closure returning a future and receives the response without its data, and `Spider::run()` takes no constructor parameters. A panic in a run is isolated too.
- **The throttle is the same state in the same cache entry.** `Throttle` methods are async and return typed values (`state()` is a `ThrottleState`), and the clock is the application's, so tests move it with `travel()`. A `ThrottlePolicy` is a struct in the configuration.
- **Configuration is `LarascraperConfig`.** Proxies are `Proxy` values (a string converts into one), `throttle` is a map of `ThrottlePolicy`, and the vision settings (`openai_key`, `vision_model`, ...) live in the same section. `openai_key` reads `OPENAI_API_KEY`; there is no `services.openai.key`. There is no `vendor:publish`: set it with `with_config`.
- **Cookies** are sent as a `Cookie` header, only to the cookie domain and its subdomains, as a cookie jar would. A cookie set by a redirect on the way to the final page is not read.
- **Proxies** go through reqwest's. `socks5://` needs the `socks` feature of reqwest, which your application can enable by depending on it (`features = ["rustls-no-provider", "socks"]`). Without it the request fails with `unsupported scheme socks5`, and a malformed proxy fails the request too: neither goes out directly.
- **`CapturedFile`** reads the text layer with `gs` or `poppler`; the `smalot` engine is a PHP library and has no equivalent. `text()` and `vision()` are async because they run processes.
- **The commands** are the same three with the same options. `make:scraper` writes a Rust file in `src/scrapers/` (and a folder for `shops/BikeScraper`) and tells you to declare the module, and `list:scrapers` prints module paths.
- **Logging** goes through `tracing`, where PHP echoes to stdout.
- **Not ported:** `FileScraper` (deprecated in the PHP package since 3.0) and the LaraClaude skill, which generates PHP.
- **The only dependencies added** are `scraper` and `ego-tree` (HTML), `roxmltree` (XML), `encoding_rs` (charsets), `base64` (the captured file the script prints), `async-trait`, `serde` and `serde_json`, `tracing` and `url`.

## Sponsors

Larascraper for Laravel Rust is supported by the following sponsors. Thank you for keeping it growing:

<p>
  <a href="https://kenodo.com"><img src="art/logo-kenodo.png" width="24" alt="Kenodo"></a>&nbsp;<a href="https://kenodo.com">Kenodo</a>&nbsp;&nbsp;&nbsp;&nbsp;
  <a href="https://andorradev.com"><img src="art/logo-andorradev.png" width="24" alt="AndorraDev"></a>&nbsp;<a href="https://andorradev.com">AndorraDev</a>
</p>

## Author

Created by [Edu Lazaro](https://edulazaro.com)

## License

Larascraper for Laravel Rust is open-sourced software licensed under the [MIT license](LICENSE.md).
