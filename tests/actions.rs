use larascraper::{ActionBuilder, BuildsActions, CaptureOptions, Condition, SubmitOptions, WaitOptions};
use serde_json::json;

fn actions(builder: ActionBuilder) -> Vec<serde_json::Value> {
    builder.get_actions().to_vec()
}

#[test]
fn click_and_the_simple_actions_build_the_expected_data() {
    let built = ActionBuilder::new()
        .click("#accept")
        .click_with("a.next", true)
        .click_and_wait("#go")
        .type_text("#q", "zelda")
        .hover(".menu")
        .check("input.opt")
        .uncheck("input.opt")
        .set_value("#hidden", "42")
        .wait(800)
        .wait_for_navigation()
        .scroll_to_bottom()
        .scroll("top");

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "click", "selector": "#accept" }),
            json!({ "type": "click", "selector": "a.next", "waitForNavigation": true }),
            json!({ "type": "click", "selector": "#go", "waitForNavigation": true }),
            json!({ "type": "type", "selector": "#q", "text": "zelda" }),
            json!({ "type": "hover", "selector": ".menu" }),
            json!({ "type": "check", "selector": "input.opt" }),
            json!({ "type": "uncheck", "selector": "input.opt" }),
            json!({ "type": "setValue", "selector": "#hidden", "value": "42" }),
            json!({ "type": "wait", "ms": 800 }),
            json!({ "type": "waitForNavigation" }),
            json!({ "type": "scroll", "to": "bottom" }),
            json!({ "type": "scroll", "to": "top" }),
        ]
    );
}

#[test]
fn press_arms_the_navigation_wait_only_when_asked() {
    let built = ActionBuilder::new().press("Enter").press_with("Enter", true);

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "press", "key": "Enter" }),
            json!({ "type": "press", "key": "Enter", "waitForNavigation": true }),
        ]
    );
}

#[test]
fn select_records_a_string_or_a_list_of_strings() {
    let built = ActionBuilder::new()
        .select("#lang", "en")
        .select("#organo", ["11", "12", "13"])
        .select("#numbers", vec![1, 2, 3])
        .select("#none", Vec::<String>::new());

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "select", "selector": "#lang", "value": "en" }),
            json!({ "type": "select", "selector": "#organo", "value": ["11", "12", "13"] }),
            json!({ "type": "select", "selector": "#numbers", "value": ["1", "2", "3"] }),
            json!({ "type": "select", "selector": "#none", "value": [] }),
        ]
    );

    // It reaches Node as a JSON list, not an object.
    assert_eq!(
        serde_json::to_string(&actions(ActionBuilder::new().select("#o", [5, 7]))).expect("json"),
        r##"[{"type":"select","selector":"#o","value":["5","7"]}]"##
    );
}

#[test]
fn wait_for_selector_builds_and_joins_lists() {
    let built = ActionBuilder::new()
        .wait_for_selector(".results")
        .wait_for_selector([".results", ".no-results"])
        .wait_for_selector(vec![" .a ", "", "  ", ".b"])
        .wait_for_selector_with(".x", WaitOptions::new().optional().timeout(1500))
        .wait_for_selector_with(".y", WaitOptions::new().timeout(500))
        .wait_for_selector_with(".z", WaitOptions::new());

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "waitForSelector", "selector": ".results" }),
            json!({ "type": "waitForSelector", "selector": ".results, .no-results" }),
            json!({ "type": "waitForSelector", "selector": ".a, .b" }),
            json!({ "type": "waitForSelector", "selector": ".x", "timeout": 1500, "optional": true }),
            json!({ "type": "waitForSelector", "selector": ".y", "timeout": 500 }),
            json!({ "type": "waitForSelector", "selector": ".z" }),
        ]
    );
}

#[test]
fn wait_for_selector_rejects_an_empty_selector() {
    let panic = std::panic::catch_unwind(|| ActionBuilder::new().wait_for_selector("   ")).expect_err("empty");
    let message = panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|message| (*message).to_owned()))
        .unwrap_or_default();

    assert!(message.contains("needs a non-empty CSS selector"), "{message}");

    assert!(std::panic::catch_unwind(|| ActionBuilder::new().wait_for_selector(Vec::<&str>::new())).is_err());
    assert!(std::panic::catch_unwind(|| ActionBuilder::new().wait_for_selector(["", " "])).is_err());
}

#[test]
fn navigation_actions_default_to_network_idle() {
    let built = ActionBuilder::new()
        .visit("https://example.com/viewer")
        .visit_with("/other", "domcontentloaded")
        .reload()
        .reload_with("domcontentloaded")
        .goto_attr("object[type*=pdf]")
        .goto_attr_with("embed", "src", "domcontentloaded");

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "goto", "url": "https://example.com/viewer", "waitUntil": "networkidle2" }),
            json!({ "type": "goto", "url": "/other", "waitUntil": "domcontentloaded" }),
            json!({ "type": "reload", "waitUntil": "networkidle2" }),
            json!({ "type": "reload", "waitUntil": "domcontentloaded" }),
            json!({ "type": "gotoAttr", "selector": "object[type*=pdf]", "attr": "href", "waitUntil": "networkidle2" }),
            json!({ "type": "gotoAttr", "selector": "embed", "attr": "src", "waitUntil": "domcontentloaded" }),
        ]
    );
}

#[test]
fn capture_takes_nothing_a_content_type_or_options() {
    let built = ActionBuilder::new()
        .capture()
        .capture_with("application/pdf")
        .capture_with(CaptureOptions::new().expect("application/zip").timeout(9000))
        .capture_with(CaptureOptions::new().timeout(100));

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "capture", "expect": null, "timeout": null }),
            json!({ "type": "capture", "expect": "application/pdf", "timeout": null }),
            json!({ "type": "capture", "expect": "application/zip", "timeout": 9000 }),
            json!({ "type": "capture", "expect": null, "timeout": 100 }),
        ]
    );
}

#[test]
fn submit_carries_the_container_to_render_into() {
    let built = ActionBuilder::new()
        .submit("form")
        .submit_with("#search", SubmitOptions::new().into("#results"))
        .submit_with("#native", SubmitOptions::new().native())
        .submit_and_capture("form.old")
        .submit_and_capture_with("form.old", Some("application/pdf"));

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "submit", "formSelector": "form", "into": null, "native": false }),
            json!({ "type": "submit", "formSelector": "#search", "into": "#results", "native": false }),
            json!({ "type": "submit", "formSelector": "#native", "into": null, "native": true }),
            json!({ "type": "submitAndCapture", "formSelector": "form.old", "expect": null }),
            json!({ "type": "submitAndCapture", "formSelector": "form.old", "expect": "application/pdf" }),
        ]
    );
}

#[test]
fn when_builds_a_conditional_action_with_then_and_else() {
    let built = ActionBuilder::new()
        .when(Condition::selector_exists("#cookie-banner"), |b| b.click("#accept"))
        .when_else(
            Condition::text_contains("No results", ".notice"),
            |b| b.click("#clear"),
            |b| b.wait_for_selector(".product"),
        );

    assert_eq!(
        actions(built),
        vec![
            json!({
                "type": "when",
                "condition": { "type": "selectorExists", "selector": "#cookie-banner" },
                "then": [{ "type": "click", "selector": "#accept" }],
            }),
            json!({
                "type": "when",
                "condition": { "type": "textContains", "text": "No results", "selector": ".notice" },
                "then": [{ "type": "click", "selector": "#clear" }],
                "else": [{ "type": "waitForSelector", "selector": ".product" }],
            }),
        ]
    );
}

#[test]
fn repeat_until_clamps_max_and_delay_and_nests_the_body() {
    let built = ActionBuilder::new()
        .repeat_until(Condition::captured(), |b| b.reload())
        .repeat_until_with(
            Condition::selector_missing("#captcha-img"),
            |b| {
                b.solve_captcha("#captcha-img", "#captcha-input")
                    .click_and_wait("#verify")
            },
            0,
            1500,
        )
        .repeat_until_with(Condition::url_contains("/done"), |b| b, 8, 400);

    let built = actions(built);

    assert_eq!(built[0]["max"], 5);
    assert_eq!(built[0]["delay"], 0);
    assert_eq!(built[0]["condition"], json!({ "type": "captured" }));
    assert_eq!(built[1]["max"], 1, "it is never unbounded and never zero");
    assert_eq!(built[1]["delay"], 1500);
    assert_eq!(built[1]["body"].as_array().map(Vec::len), Some(2));
    assert_eq!(built[1]["body"][0]["type"], "solveCaptcha");
    assert_eq!(built[2]["max"], 8);
    assert_eq!(built[2]["body"], json!([]));
}

#[test]
fn solve_captcha_defaults_to_the_ocr_solver_and_carries_options() {
    let built = ActionBuilder::new()
        .solve_captcha("#img", "#in")
        .solve_captcha_with(
            "#img",
            "#in",
            json!({ "solver": "vision", "model": "gpt-4o-mini", "strip": false }),
        )
        .solve_captcha_with("#img", "#in", json!({ "whitelist": "abc", "psm": 8 }));

    assert_eq!(
        actions(built),
        vec![
            json!({ "type": "solveCaptcha", "imageSelector": "#img", "inputSelector": "#in", "solver": "ocr", "options": {} }),
            json!({
                "type": "solveCaptcha",
                "imageSelector": "#img",
                "inputSelector": "#in",
                "solver": "vision",
                "options": { "solver": "vision", "model": "gpt-4o-mini", "strip": false },
            }),
            json!({
                "type": "solveCaptcha",
                "imageSelector": "#img",
                "inputSelector": "#in",
                "solver": "ocr",
                "options": { "whitelist": "abc", "psm": 8 },
            }),
        ]
    );
}

#[test]
fn condition_factories_build_their_descriptors() {
    assert_eq!(
        Condition::selector_exists(".a"),
        json!({ "type": "selectorExists", "selector": ".a" })
    );
    assert_eq!(
        Condition::selector_missing(".a"),
        json!({ "type": "selectorMissing", "selector": ".a" })
    );
    assert_eq!(
        Condition::text_contains("hi", None),
        json!({ "type": "textContains", "text": "hi" })
    );
    assert_eq!(
        Condition::text_contains("hi", "p.note"),
        json!({ "type": "textContains", "text": "hi", "selector": "p.note" })
    );
    assert_eq!(
        Condition::url_contains("/x"),
        json!({ "type": "urlContains", "text": "/x" })
    );
    assert_eq!(Condition::captured(), json!({ "type": "captured" }));
}
