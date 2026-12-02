use std::collections::BTreeMap;

use larascraper::dom::{decode_html, normalize_whitespace};
use larascraper::{Crawler, Document, Input, ScrapeException};
use serde_json::{Value, json};

#[derive(Default)]
struct BikeCrawler;

impl Crawler for BikeCrawler {
    type Output = Value;

    fn handle(&self, this: &Document) -> larascraper::Result<Value> {
        Ok(json!({
            "name": this.filter("h1").text(""),
            "price": this.filter(".price").text(""),
            "url": this.filter("a.buy").attr("href"),
            "specs": this.filter("ul.specs li").each(|li| li.text("")),
        }))
    }
}

const BIKE: &str = r#"
<html><head><title>Bike</title></head><body>
  <h1>  Road   bike
  </h1>
  <span class="price">1 200 €</span>
  <a class="buy" href="/buy/4">Buy</a>
  <ul class="specs"><li>Carbon</li><li> 7.8 kg </li><li>Disc</li></ul>
</body></html>"#;

#[test]
fn a_crawler_parses_a_document_standalone() {
    let expected = json!({
        "name": "Road bike",
        "price": "1 200 €",
        "url": "/buy/4",
        "specs": ["Carbon", "7.8 kg", "Disc"],
    });

    // The standard entry, and the legacy `create(...).parse()`.
    assert_eq!(BikeCrawler::run(BIKE).expect("parsed"), expected);
    assert_eq!(BikeCrawler::create(BIKE).parse().expect("parsed"), expected);
}

#[test]
fn missing_things_give_defaults_not_failures() {
    let data = BikeCrawler::run("<p>nothing here</p>").expect("parsed");

    assert_eq!(data, json!({ "name": "", "price": "", "url": null, "specs": [] }));
}

#[test]
fn text_collapses_whitespace_like_symfony() {
    assert_eq!(normalize_whitespace("  a \n\t b   c  "), "a b c");
    assert_eq!(normalize_whitespace(""), "");
    assert_eq!(normalize_whitespace(" \n "), "");
    // A non breaking space is not whitespace to the regex Symfony uses.
    assert_eq!(normalize_whitespace("a\u{a0}b"), "a\u{a0}b");
}

#[test]
fn malformed_html_is_read_the_way_a_browser_reads_it() {
    let document = Document::new("<div><p>one<p>two<b>bold<div class=late>after</div></b></div><span>unclosed");

    assert_eq!(document.filter("p").count(), 2);
    assert_eq!(document.filter("p").first().text(""), "one");
    assert_eq!(document.filter("p").last().text(""), "twobold");
    assert_eq!(document.filter(".late").text(""), "after");
    assert_eq!(document.filter("span").text(""), "unclosed");
}

#[test]
fn a_document_with_no_html_at_all_still_parses() {
    let document = Document::new("just some text, no markup");

    assert_eq!(document.filter("body").text(""), "just some text, no markup");
    assert!(document.filter("h1").is_empty());
}

#[test]
fn an_empty_document_has_nothing_to_find() {
    assert!(Document::new("").filter("div").is_empty());
}

#[test]
fn tag_soup_with_entities_and_stray_brackets() {
    let document = Document::new("<p>Fish &amp; chips &lt;3 &euro;5 &#169;</p><p>a < b > c</p>");

    assert_eq!(document.filter("p").first().text(""), "Fish & chips <3 €5 ©");
    assert_eq!(document.filter("p").last().text(""), "a < b > c");
}

#[test]
fn attributes_nodes_and_markup() {
    let document = Document::new(r#"<div id="box" class="a b" data-id="7"><p>hi <i>there</i></p><p></p></div>"#);
    let boxed = document.filter("#box");

    assert_eq!(boxed.attr("data-id").as_deref(), Some("7"));
    assert_eq!(boxed.attr("missing"), None);
    assert_eq!(boxed.node_name().as_deref(), Some("div"));
    assert_eq!(boxed.filter("p").first().html(""), "hi <i>there</i>");
    assert_eq!(boxed.filter("p").first().outer_html(), "<p>hi <i>there</i></p>");
    assert_eq!(boxed.filter("p").first().inner_text(""), "hi");
    assert_eq!(boxed.children().count(), 2);
    assert_eq!(document.filter("i").parents().first().node_name().as_deref(), Some("p"));
    assert_eq!(document.filter("i").closest("div.a").attr("id").as_deref(), Some("box"));
    assert!(document.filter("i").closest("table").is_empty());
}

#[test]
fn nodes_can_be_picked_reduced_and_extracted() {
    let document =
        Document::new(r#"<ul><li><a href="/1">One</a></li><li><a>Two</a></li><li><a href="/3">Three</a></li></ul>"#);
    let items = document.filter("li");

    assert_eq!(items.count(), 3);
    assert_eq!(items.eq(1).text(""), "Two");
    assert_eq!(items.eq(9).text("fallback"), "fallback");
    assert_eq!(items.last().text(""), "Three");

    let linked = items.reduce(|item, _| item.filter("a[href]").count() == 1);

    assert_eq!(linked.count(), 2);

    assert_eq!(
        document.filter("a").extract(&["_text", "href"]),
        vec![
            vec!["One".to_owned(), "/1".to_owned()],
            vec!["Two".to_owned(), String::new()],
            vec!["Three".to_owned(), "/3".to_owned()],
        ]
    );

    assert_eq!(
        items.each_indexed(|item, position| format!("{position}:{}", item.text(""))),
        ["0:One", "1:Two", "2:Three"]
    );
}

#[test]
fn filter_on_nodes_includes_the_node_itself_and_does_not_repeat_matches() {
    let document = Document::new("<ul><li>a<ul><li>b</li></ul></li></ul>");

    // The outer li and the inner one, each once, in document order.
    let all = document.filter("li");

    assert_eq!(all.count(), 2);
    assert_eq!(all.filter("li").count(), 2);
    assert_eq!(all.first().filter("li").count(), 2);
}

#[test]
fn an_invalid_selector_is_reported_as_a_logic_error_by_try_filter() {
    let document = Document::new("<p>x</p>");

    let error = document.try_filter("p[").expect_err("not a selector");

    assert!(error.to_string().starts_with("Invalid CSS selector [p[]"), "{error}");
}

#[test]
fn raw_returns_the_exact_input() {
    let document = Document::new("  <p>exactly this</p>\n");

    assert_eq!(document.raw(), &Input::Text("  <p>exactly this</p>\n".to_owned()));
    assert_eq!(document.raw().as_text(), Some("  <p>exactly this</p>\n"));
}

#[derive(Default)]
struct SplitCrawler;

impl Crawler for SplitCrawler {
    type Output = String;

    fn handle(&self, this: &Document) -> larascraper::Result<String> {
        Ok(format!(
            "{}|{}",
            this.raw().part("meta").unwrap_or_default(),
            this.raw().part("body").unwrap_or_default()
        ))
    }
}

#[test]
fn raw_returns_the_parts_of_a_multi_part_document() {
    assert_eq!(
        SplitCrawler::run([("meta", "m-42"), ("body", "<p>b</p>")]).expect("parsed"),
        "m-42|<p>b</p>"
    );

    let parts: BTreeMap<String, String> =
        [("meta".to_owned(), "x".to_owned()), ("body".to_owned(), "y".to_owned())].into();

    assert_eq!(SplitCrawler::run(parts).expect("parsed"), "x|y");
}

#[test]
fn filter_on_a_non_string_input_is_a_clear_logic_error() {
    let document = Document::new([("a", "b")]);

    let error = document.try_filter("p").expect_err("there is no document");

    assert_eq!(
        error.to_string(),
        "filter() needs a string document; got array. Use raw() for non-string input."
    );
    assert!(document.try_filter_xml("p").is_err());
    assert!(document.try_html().is_err());

    let panic = std::panic::catch_unwind(|| Document::new([("a", "b")]).filter("p")).expect_err("filter panics");
    let message = panic.downcast_ref::<String>().cloned().unwrap_or_default();

    assert!(message.contains("needs a string document"), "{message}");
}

#[test]
fn html_returns_the_whole_document() {
    let html = Document::new("<p>hi</p>").html();

    assert!(html.starts_with("<html>"), "{html}");
    assert!(html.contains("<body><p>hi</p></body>"), "{html}");
}

#[derive(Default)]
struct FeedCrawler;

impl Crawler for FeedCrawler {
    type Output = Vec<(String, String, String)>;

    fn handle(&self, this: &Document) -> larascraper::Result<Self::Output> {
        Ok(this.filter_xml("item").each(|item| {
            (
                item.filter("title").text(""),
                item.filter("link").text(""),
                item.filter("guid").attr("isPermaLink").unwrap_or_default(),
            )
        }))
    }
}

const FEED: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <channel>
    <title>Feed</title>
    <link>https://example.com/</link>
    <item>
      <title><![CDATA[Fish & Chips]]></title>
      <link>https://example.com/fish</link>
      <guid isPermaLink="true">https://example.com/fish</guid>
      <dc:creator>Edu</dc:creator>
    </item>
    <item>
      <title>Second</title>
      <link>https://example.com/second</link>
      <guid isPermaLink="false">second</guid>
      <dc:creator>Ana</dc:creator>
    </item>
  </channel>
</rss>"#;

#[test]
fn filter_xml_selects_nodes_from_an_xml_string() {
    // `link` is a void element in HTML; in a feed it holds the address.
    assert_eq!(
        FeedCrawler::run(FEED).expect("parsed"),
        vec![
            (
                "Fish & Chips".to_owned(),
                "https://example.com/fish".to_owned(),
                "true".to_owned()
            ),
            (
                "Second".to_owned(),
                "https://example.com/second".to_owned(),
                "false".to_owned()
            ),
        ]
    );
}

#[test]
fn xml_selectors_cover_combinators_attributes_namespaces_and_structure() {
    let document = Document::new(FEED);

    assert_eq!(document.filter_xml("channel > item").count(), 2);
    assert_eq!(document.filter_xml("channel > title").text(""), "Feed");
    assert_eq!(document.filter_xml("rss item title").count(), 2);
    assert_eq!(
        document.filter_xml("item:first-child").count(),
        0,
        "the title comes first in the channel"
    );
    assert_eq!(document.filter_xml("item:nth-child(3) title").text(""), "Fish & Chips");
    assert_eq!(document.filter_xml("guid[isPermaLink=true]").count(), 1);
    assert_eq!(document.filter_xml("guid[isPermaLink^=fal]").text(""), "second");
    assert_eq!(document.filter_xml("guid[isPermaLink$=ue]").count(), 1);
    assert_eq!(document.filter_xml("guid[isPermaLink*=l]").count(), 1);
    assert_eq!(document.filter_xml("dc|creator").count(), 2);
    assert_eq!(document.filter_xml("*|creator").count(), 2);
    assert_eq!(document.filter_xml("item + item title").text(""), "Second");
    assert_eq!(document.filter_xml("title ~ item").count(), 2);
    assert_eq!(document.filter_xml("item, channel > title").count(), 3);
    assert_eq!(
        document.filter_xml("item:not(:last-child) title").text(""),
        "Fish & Chips"
    );
    assert_eq!(document.filter_xml("item:nth-child(odd)").count(), 1);
    assert_eq!(document.filter_xml("item:nth-child(2n+4)").count(), 1);
    assert_eq!(document.filter_xml("item:nth-child(-n+3)").count(), 1);
    assert!(document.filter_xml("Item").is_empty(), "XML names are case sensitive");
}

#[test]
fn the_xml_document_is_parsed_once_and_reused() {
    let document = Document::new(FEED);

    assert_eq!(document.filter_xml("item").count(), 2);
    assert_eq!(document.filter_xml("item").count(), 2);
    // The same input still reads as HTML on the other side.
    assert_eq!(document.filter("title").first().text(""), "Feed");
}

#[test]
fn a_document_that_is_not_well_formed_xml_yields_nothing() {
    assert!(Document::new("<rss><item></rss>").filter_xml("item").is_empty());
    assert!(Document::new("").filter_xml("item").is_empty());
}

#[test]
fn xml_nodes_give_their_markup_and_attributes() {
    let document = Document::new(r#"<a><b x="1">t &amp; <c/>u</b></a>"#);
    let b = document.filter_xml("b");

    assert_eq!(b.attr("x").as_deref(), Some("1"));
    assert_eq!(b.text(""), "t & u");
    assert_eq!(b.inner_text(""), "t & u");
    assert_eq!(b.html(""), "t &amp; <c/>u");
    assert_eq!(b.outer_html(), r#"<b x="1">t &amp; <c/>u</b>"#);
    assert_eq!(b.children().first().node_name().as_deref(), Some("c"));
    assert_eq!(document.filter_xml("c").closest("a").node_name().as_deref(), Some("a"));
}

#[derive(Default)]
struct StrictCrawler;

impl Crawler for StrictCrawler {
    type Output = String;

    fn handle(&self, this: &Document) -> larascraper::Result<String> {
        if this.filter("h1").is_empty() {
            return Err(ScrapeException::new("no_title").into());
        }

        Ok(this.filter("h1").text(""))
    }
}

#[test]
fn a_content_failure_comes_out_as_a_scrape_exception() {
    let error = StrictCrawler::run("<p>captcha</p>").expect_err("no title");

    assert_eq!(error.as_scrape().map(ScrapeException::error), Some("no_title"));
}

#[test]
fn the_charset_comes_from_the_bom_then_the_header_then_the_meta_then_the_bytes() {
    // A UTF-8 byte order mark.
    assert_eq!(decode_html(b"\xEF\xBB\xBF<p>\xC3\xB1</p>", None), "<p>ñ</p>");
    // A UTF-16 little endian one.
    assert_eq!(decode_html(b"\xFF\xFE<\0p\0>\0\xF1\0", None), "<p>ñ");
    // The header beats the meta.
    assert_eq!(
        decode_html(b"<meta charset=utf-8>\xF1", Some("text/html; charset=iso-8859-1")),
        "<meta charset=utf-8>ñ"
    );
    // The meta, in both spellings.
    assert_eq!(
        decode_html(b"<meta charset=\"windows-1252\"><p>\x80", None),
        "<meta charset=\"windows-1252\"><p>€"
    );
    assert_eq!(
        decode_html(
            b"<meta http-equiv=\"Content-Type\" content=\"text/html; charset=ISO-8859-1\">\xE9",
            None
        ),
        "<meta http-equiv=\"Content-Type\" content=\"text/html; charset=ISO-8859-1\">é"
    );
    // Nothing declared: valid UTF-8 stays, anything else is Latin-1.
    assert_eq!(decode_html("<p>ñandú</p>".as_bytes(), None), "<p>ñandú</p>");
    assert_eq!(decode_html(b"<p>\xF1</p>", None), "<p>ñ</p>");
    // A charset nobody knows is ignored.
    assert_eq!(
        decode_html("<p>ñ</p>".as_bytes(), Some("text/html; charset=martian")),
        "<p>ñ</p>"
    );
}
