//! Browser actions: a query builder for the page.
//!
//! These methods build an ordered list of actions that Puppeteer runs in a single browser session,
//! after navigating to the URL and before grabbing the final HTML. The waits happen inside Node,
//! where the page is alive. Rust only describes the recipe.
//!
//! `when` and `repeat_until` add control flow: a closure receives a sub-builder you chain actions
//! on, and the Node runner evaluates the condition against the live page to decide which branch, or
//! how many loops, to run. The condition must be evaluable in JavaScript, which is why the
//! [`Condition`](crate::Condition) helper builds data and nothing else.

use serde_json::{Map, Value, json};

/// The selector or selectors a wait accepts: one, or a list of which any will do.
pub trait IntoSelectors {
    /// The selectors, as given.
    fn into_selectors(self) -> Vec<String>;
}

impl IntoSelectors for &str {
    fn into_selectors(self) -> Vec<String> {
        vec![self.to_owned()]
    }
}

impl IntoSelectors for String {
    fn into_selectors(self) -> Vec<String> {
        vec![self]
    }
}

impl<S: AsRef<str>> IntoSelectors for Vec<S> {
    fn into_selectors(self) -> Vec<String> {
        self.iter().map(|selector| selector.as_ref().to_owned()).collect()
    }
}

impl<S: AsRef<str>, const N: usize> IntoSelectors for [S; N] {
    fn into_selectors(self) -> Vec<String> {
        self.iter().map(|selector| selector.as_ref().to_owned()).collect()
    }
}

impl<S: AsRef<str>> IntoSelectors for &[S] {
    fn into_selectors(self) -> Vec<String> {
        self.iter().map(|selector| selector.as_ref().to_owned()).collect()
    }
}

/// The value or values `select` chooses: one option, or several for a `<select multiple>`.
pub trait SelectValue {
    /// The JSON the Node script reads: a string, or a list of strings.
    fn into_value(self) -> Value;
}

impl SelectValue for &str {
    fn into_value(self) -> Value {
        Value::String(self.to_owned())
    }
}

impl SelectValue for String {
    fn into_value(self) -> Value {
        Value::String(self)
    }
}

impl<T: ToString> SelectValue for Vec<T> {
    fn into_value(self) -> Value {
        Value::Array(self.iter().map(|value| Value::String(value.to_string())).collect())
    }
}

impl<T: ToString, const N: usize> SelectValue for [T; N] {
    fn into_value(self) -> Value {
        Value::Array(self.iter().map(|value| Value::String(value.to_string())).collect())
    }
}

impl<T: ToString> SelectValue for &[T] {
    fn into_value(self) -> Value {
        Value::Array(self.iter().map(|value| Value::String(value.to_string())).collect())
    }
}

/// The options of `wait_for_selector_with`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WaitOptions {
    /// Treat a timeout as a valid outcome: the element may legitimately never appear, such as in an
    /// empty result set, so the run continues instead of failing.
    pub optional: bool,
    /// Overrides the global timeout for this one wait, in milliseconds.
    pub timeout: Option<u64>,
}

impl WaitOptions {
    /// No options: a timeout fails the run.
    pub fn new() -> Self {
        Self::default()
    }

    /// Swallow a timeout and continue.
    #[must_use]
    pub fn optional(mut self) -> Self {
        self.optional = true;

        self
    }

    /// Wait at most this many milliseconds.
    #[must_use]
    pub fn timeout(mut self, milliseconds: u64) -> Self {
        self.timeout = Some(milliseconds);

        self
    }
}

/// The options of `capture_with`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureOptions {
    /// A content type substring to accept, such as `application/pdf`. `None` takes the first file.
    pub expect: Option<String>,
    /// Milliseconds to wait for the response.
    pub timeout: Option<u64>,
}

impl CaptureOptions {
    /// The first file-like response.
    pub fn new() -> Self {
        Self::default()
    }

    /// Accept this content type.
    #[must_use]
    pub fn expect(mut self, content_type: impl Into<String>) -> Self {
        self.expect = Some(content_type.into());

        self
    }

    /// Wait this many milliseconds for the response.
    #[must_use]
    pub fn timeout(mut self, milliseconds: u64) -> Self {
        self.timeout = Some(milliseconds);

        self
    }
}

impl From<&str> for CaptureOptions {
    fn from(expect: &str) -> Self {
        Self::new().expect(expect)
    }
}

impl From<String> for CaptureOptions {
    fn from(expect: String) -> Self {
        Self::new().expect(expect)
    }
}

/// The options of `submit_with`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubmitOptions {
    /// The selector of the element to render an HTML response into.
    pub into: Option<String>,
    /// Fire the form's own submit event instead of requesting it here.
    pub native: bool,
}

impl SubmitOptions {
    /// Submit in the page with a request of its own.
    pub fn new() -> Self {
        Self::default()
    }

    /// Render an HTML response into the element at `selector`.
    #[must_use]
    pub fn into(mut self, selector: impl Into<String>) -> Self {
        self.into = Some(selector.into());

        self
    }

    /// Let the page do everything: its handler, its headers, its rendering.
    #[must_use]
    pub fn native(mut self) -> Self {
        self.native = true;

        self
    }
}

/// A lightweight builder used to collect a branch of browser actions.
///
/// Closures passed to `when` and `repeat_until` receive one and chain the same action methods the
/// fetch chain has. It only accumulates actions; it does not run anything.
#[derive(Debug, Clone, Default)]
pub struct ActionBuilder {
    actions: Vec<Value>,
}

impl ActionBuilder {
    /// An empty branch.
    pub fn new() -> Self {
        Self::default()
    }
}

/// The browser actions, chainable on the fetch chain and on the sub-builders of `when` and
/// `repeat_until`.
pub trait BuildsActions: Sized {
    /// Append an action to the list.
    fn push_action(self, action: Value) -> Self;

    /// The built action list, used to nest a sub-builder's actions.
    fn get_actions(&self) -> &[Value];

    /// Click an element matching the CSS selector, waiting for it first.
    fn click(self, selector: &str) -> Self {
        self.click_with(selector, false)
    }

    /// Click an element. Pass `true` when the click triggers a page load, so the wait is armed before
    /// the click and cannot lose a race. For clicks that only update the DOM, use [`click`](Self::click).
    fn click_with(self, selector: &str, wait_for_navigation: bool) -> Self {
        let mut action = json!({ "type": "click", "selector": selector });

        if wait_for_navigation {
            action["waitForNavigation"] = json!(true);
        }

        self.push_action(action)
    }

    /// Click an element and wait for the resulting navigation to finish.
    fn click_and_wait(self, selector: &str) -> Self {
        self.click_with(selector, true)
    }

    /// Type text into an input matching the CSS selector, waiting for it first.
    fn type_text(self, selector: &str, text: &str) -> Self {
        self.push_action(json!({ "type": "type", "selector": selector, "text": text }))
    }

    /// Select one or more options, by value, on a `<select>`.
    ///
    /// Pass a string to select a single option. Pass a list to select several at once on a
    /// `<select multiple>`: they are applied in a single call so earlier values are not deselected.
    /// Every element reaches Puppeteer as a string.
    fn select(self, selector: &str, value: impl SelectValue) -> Self {
        self.push_action(json!({ "type": "select", "selector": selector, "value": value.into_value() }))
    }

    /// Set the value of an element directly, waiting for it first, firing `input` and `change` so
    /// JavaScript widgets react. For hidden inputs a custom widget populates, and fields that `type`
    /// and `select` cannot reach.
    fn set_value(self, selector: &str, value: &str) -> Self {
        self.push_action(json!({ "type": "setValue", "selector": selector, "value": value }))
    }

    /// Tick every checkbox matching the selector, firing a bubbling `change` event so JavaScript
    /// widgets react. Already ticked boxes are left alone, and no match is a silent no-op.
    fn check(self, selector: &str) -> Self {
        self.push_action(json!({ "type": "check", "selector": selector }))
    }

    /// Untick every checkbox matching the selector, firing a bubbling `change` event.
    fn uncheck(self, selector: &str) -> Self {
        self.push_action(json!({ "type": "uncheck", "selector": selector }))
    }

    /// Hover over an element matching the CSS selector.
    fn hover(self, selector: &str) -> Self {
        self.push_action(json!({ "type": "hover", "selector": selector }))
    }

    /// Press a keyboard key, such as `Enter`, `Tab` or `Escape`.
    fn press(self, key: &str) -> Self {
        self.press_with(key, false)
    }

    /// Press a key. Pass `true` when it submits a form or triggers navigation, so the wait is armed
    /// before the press.
    fn press_with(self, key: &str, wait_for_navigation: bool) -> Self {
        let mut action = json!({ "type": "press", "key": key });

        if wait_for_navigation {
            action["waitForNavigation"] = json!(true);
        }

        self.push_action(action)
    }

    /// Wait until an element appears in the DOM.
    ///
    /// Pass a selector, or a list of selectors to wait for any of them: the list is grouped into one
    /// comma selector, so the wait resolves as soon as the first match appears.
    ///
    /// # Panics
    ///
    /// Panics when the selector is empty, as PHP throws an `InvalidArgumentException`.
    fn wait_for_selector(self, selector: impl IntoSelectors) -> Self {
        self.wait_for_selector_with(selector, WaitOptions::new())
    }

    /// Wait until an element appears, with options.
    ///
    /// By default a timeout fails the run. With `optional` a timeout is a valid outcome and the run
    /// continues. `timeout` overrides the global timeout for this one wait.
    ///
    /// # Panics
    ///
    /// Panics when the selector is empty.
    fn wait_for_selector_with(self, selector: impl IntoSelectors, options: WaitOptions) -> Self {
        let parts: Vec<String> = selector
            .into_selectors()
            .iter()
            .map(|part| part.trim().to_owned())
            .filter(|part| !part.is_empty())
            .collect();

        let selector = parts.join(", ");

        assert!(
            !selector.trim().is_empty(),
            "wait_for_selector() needs a non-empty CSS selector (or a list with at least one non-empty selector)."
        );

        let mut action = json!({ "type": "waitForSelector", "selector": selector });

        if let Some(timeout) = options.timeout {
            action["timeout"] = json!(timeout);
        }

        if options.optional {
            action["optional"] = json!(true);
        }

        self.push_action(action)
    }

    /// Wait for a navigation or reload to finish.
    fn wait_for_navigation(self) -> Self {
        self.push_action(json!({ "type": "waitForNavigation" }))
    }

    /// Wait a fixed amount of time, in milliseconds.
    fn wait(self, ms: u64) -> Self {
        self.push_action(json!({ "type": "wait", "ms": ms }))
    }

    /// Scroll the page to `bottom` or `top`, which is useful for lazy and infinite content.
    fn scroll(self, to: &str) -> Self {
        self.push_action(json!({ "type": "scroll", "to": to }))
    }

    /// Scroll to the bottom of the page.
    fn scroll_to_bottom(self) -> Self {
        self.scroll("bottom")
    }

    /// Solve a simple image captcha and type the answer into an input, with the default OCR solver.
    fn solve_captcha(self, image_selector: &str, input_selector: &str) -> Self {
        self.solve_captcha_with(image_selector, input_selector, json!({}))
    }

    /// Solve a simple image captcha and type the answer into an input.
    ///
    /// Screenshots the captcha image, reads it, and types the result into the field. The `solver`
    /// option picks how: `ocr` (the default) uses tesseract.js and jimp, optional Node packages
    /// installed with `larascraper:install --captcha`, and takes `whitelist`, `psm`, `crop`, `scale`,
    /// `threshold`, `contrast` and `lang`. `vision` asks an OpenAI vision model, which is more
    /// accurate on distorted captchas and costs an API call per solve, and takes `apiKey`, `model`
    /// and `strip`.
    fn solve_captcha_with(self, image_selector: &str, input_selector: &str, options: Value) -> Self {
        let solver = options.get("solver").cloned().unwrap_or_else(|| json!("ocr"));
        let options = if options.is_null() {
            Value::Object(Map::new())
        } else {
            options
        };

        self.push_action(json!({
            "type": "solveCaptcha",
            "imageSelector": image_selector,
            "inputSelector": input_selector,
            "solver": solver,
            "options": options,
        }))
    }

    /// Submit a form in the page, with `fetch`.
    ///
    /// It reads the form's fields exactly as a browser would, unchecked boxes and disabled inputs
    /// stay out, every selected option of a multiple select goes in, and requests its action with the
    /// form's own method. Use it when clicking the submit button does not work: a widget that
    /// swallows the click, a handler bound to another element, a button covered by an open dropdown.
    ///
    /// The page does not see the response unless you say where to put it, with
    /// [`submit_with`](Self::submit_with) and `into`.
    fn submit(self, form_selector: &str) -> Self {
        self.submit_with(form_selector, SubmitOptions::new())
    }

    /// Submit a form with options: `into` renders an HTML response into a container, and `native`
    /// fires the form's own submit event so the page does everything itself.
    fn submit_with(self, form_selector: &str, options: SubmitOptions) -> Self {
        self.push_action(json!({
            "type": "submit",
            "formSelector": form_selector,
            "into": options.into,
            "native": options.native,
        }))
    }

    /// Submit a form and capture the response if it is a file.
    ///
    /// Deprecated in the PHP package: use `submit` and `capture` instead.
    fn submit_and_capture(self, form_selector: &str) -> Self {
        self.submit_and_capture_with(form_selector, None)
    }

    /// Submit a form and capture the response when its content type contains `expect`.
    fn submit_and_capture_with(self, form_selector: &str, expect: Option<&str>) -> Self {
        self.push_action(json!({
            "type": "submitAndCapture",
            "formSelector": form_selector,
            "expect": expect,
        }))
    }

    /// Capture the binary of the response triggered by the preceding action: a click, a navigation
    /// or a submit that leads to a PDF or other file. It takes the first file-like response; use
    /// [`capture_with`](Self::capture_with) to pick one.
    fn capture(self) -> Self {
        self.capture_with(CaptureOptions::new())
    }

    /// Capture a file-like response, by content type substring (`"application/pdf"`) or with
    /// [`CaptureOptions`].
    fn capture_with(self, options: impl Into<CaptureOptions>) -> Self {
        let options = options.into();

        self.push_action(json!({
            "type": "capture",
            "expect": options.expect,
            "timeout": options.timeout,
        }))
    }

    /// Navigate to the URL held in an element's attribute, `href` by default, resolved against the
    /// current page. Useful when the next page's URL lives in an attribute rather than a link, such
    /// as `<object data="...">` and `<embed src="...">` PDF viewers.
    fn goto_attr(self, selector: &str) -> Self {
        self.goto_attr_with(selector, "href", "networkidle2")
    }

    /// Navigate to the URL held in an attribute, with the attribute and the Puppeteer navigation wait
    /// condition. Use `domcontentloaded` for sites that keep connections open and never go idle.
    fn goto_attr_with(self, selector: &str, attr: &str, wait_until: &str) -> Self {
        self.push_action(json!({
            "type": "gotoAttr",
            "selector": selector,
            "attr": attr,
            "waitUntil": wait_until,
        }))
    }

    /// Reload the current page, handy inside `repeat_until` when each attempt needs a freshly
    /// regenerated page, such as a new captcha image.
    fn reload(self) -> Self {
        self.reload_with("networkidle2")
    }

    /// Reload the current page with a Puppeteer navigation wait condition.
    fn reload_with(self, wait_until: &str) -> Self {
        self.push_action(json!({ "type": "reload", "waitUntil": wait_until }))
    }

    /// Navigate to an absolute or relative URL as a step of the flow, such as returning to a viewer
    /// page at the start of each `repeat_until` iteration.
    fn visit(self, url: &str) -> Self {
        self.visit_with(url, "networkidle2")
    }

    /// Navigate with a Puppeteer navigation wait condition.
    fn visit_with(self, url: &str, wait_until: &str) -> Self {
        self.push_action(json!({ "type": "goto", "url": url, "waitUntil": wait_until }))
    }

    /// Run a branch of actions when a condition holds, evaluated against the live page.
    ///
    /// The condition is data built with [`Condition`](crate::Condition), not a boolean. The closure
    /// receives a sub-builder to chain actions on.
    fn when(self, condition: Value, then: impl FnOnce(ActionBuilder) -> ActionBuilder) -> Self {
        let action = json!({
            "type": "when",
            "condition": condition,
            "then": branch(then),
        });

        self.push_action(action)
    }

    /// Like [`when`](Self::when), with a branch for when the condition is false.
    fn when_else(
        self,
        condition: Value,
        then: impl FnOnce(ActionBuilder) -> ActionBuilder,
        otherwise: impl FnOnce(ActionBuilder) -> ActionBuilder,
    ) -> Self {
        let action = json!({
            "type": "when",
            "condition": condition,
            "then": branch(then),
            "else": branch(otherwise),
        });

        self.push_action(action)
    }

    /// Repeat a branch of actions until a condition holds, at most five times.
    fn repeat_until(self, condition: Value, body: impl FnOnce(ActionBuilder) -> ActionBuilder) -> Self {
        self.repeat_until_with(condition, body, 5, 0)
    }

    /// Repeat a branch of actions until a condition holds, or `max` is reached.
    ///
    /// Useful for retry-until-it-works flows, such as solving a captcha until its image disappears.
    /// The loop is always bounded: `max` is clamped to at least 1, so it can never run unbounded and
    /// hammer a server. `delay` is the milliseconds between iterations, recommended when each one
    /// hits a remote server.
    fn repeat_until_with(
        self,
        condition: Value,
        body: impl FnOnce(ActionBuilder) -> ActionBuilder,
        max: u64,
        delay: u64,
    ) -> Self {
        let action = json!({
            "type": "repeatUntil",
            "condition": condition,
            "max": max.max(1),
            "delay": delay,
            "body": branch(body),
        });

        self.push_action(action)
    }
}

/// Run a closure against a fresh builder and return its action list.
fn branch(callback: impl FnOnce(ActionBuilder) -> ActionBuilder) -> Vec<Value> {
    callback(ActionBuilder::new()).actions
}

impl BuildsActions for ActionBuilder {
    fn push_action(mut self, action: Value) -> Self {
        self.actions.push(action);

        self
    }

    fn get_actions(&self) -> &[Value] {
        &self.actions
    }
}
