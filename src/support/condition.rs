use serde_json::{Value, json};

/// Factory of conditions for `when` and `repeat_until`.
///
/// A condition is plain data that the Node runner evaluates against the live page at runtime. Rust
/// is not inside the browser, so it can only describe what to check, not run the check.
pub struct Condition;

impl Condition {
    /// True when an element matching the selector exists in the DOM.
    pub fn selector_exists(selector: &str) -> Value {
        json!({ "type": "selectorExists", "selector": selector })
    }

    /// True when no element matching the selector exists in the DOM.
    pub fn selector_missing(selector: &str) -> Value {
        json!({ "type": "selectorMissing", "selector": selector })
    }

    /// True when the text is found, within `selector` when given, otherwise in the whole page.
    pub fn text_contains<'a>(text: &str, selector: impl Into<Option<&'a str>>) -> Value {
        let mut condition = json!({ "type": "textContains", "text": text });

        if let Some(selector) = selector.into() {
            condition["selector"] = json!(selector);
        }

        condition
    }

    /// True when the current page URL contains the substring.
    pub fn url_contains(text: &str) -> Value {
        json!({ "type": "urlContains", "text": text })
    }

    /// True once a file has been captured. Use it inside `repeat_until` to stop as soon as the file
    /// arrives.
    pub fn captured() -> Value {
        json!({ "type": "captured" })
    }
}
