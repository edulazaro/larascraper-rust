//! Reading a document: the equivalent of Symfony's `DomCrawler`.
//!
//! Symfony maps onto the `scraper` crate: CSS selectors over html5ever, which parses broken markup
//! the way a browser does. XML goes through a small tree of its own, see [`crate::xml`]. XPath is not
//! offered: the selectors a scraper actually writes are CSS, and no maintained Rust XPath crate is
//! worth the dependency.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use ego_tree::NodeId;
use scraper::{ElementRef, Html, Selector as HtmlSelector};

use crate::error::{Error, Result};
use crate::xml::{Selector as XmlSelector, XmlTree};

/// The raw input of a crawler: a document, or the named parts of one fetch that yielded several.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// An HTML, XML or arbitrary text document.
    Text(String),
    /// Named parts, read through `raw()`.
    Parts(BTreeMap<String, String>),
}

impl From<&str> for Input {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Input {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

impl From<&String> for Input {
    fn from(text: &String) -> Self {
        Self::Text(text.clone())
    }
}

impl From<BTreeMap<String, String>> for Input {
    fn from(parts: BTreeMap<String, String>) -> Self {
        Self::Parts(parts)
    }
}

impl<K: Into<String>, V: Into<String>, const N: usize> From<[(K, V); N]> for Input {
    fn from(parts: [(K, V); N]) -> Self {
        Self::Parts(
            parts
                .into_iter()
                .map(|(name, part)| (name.into(), part.into()))
                .collect(),
        )
    }
}

impl Input {
    /// The input as a string, when it is a document.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            Self::Parts(_) => None,
        }
    }

    /// One part of a multi-part input.
    pub fn part(&self, name: &str) -> Option<&str> {
        match self {
            Self::Parts(parts) => parts.get(name).map(String::as_str),
            Self::Text(_) => None,
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Self::Text(_) => "string",
            Self::Parts(_) => "array",
        }
    }
}

/// The document a crawler reads: the raw input and, for a string, the parsed trees.
///
/// Inside `handle` it is `this`, the equivalent of the PHP crawler itself: `this.filter("h1")` is
/// `$this->filter('h1')`.
pub struct Document {
    input: Input,
    html: OnceCell<Rc<Html>>,
    xml: OnceCell<Rc<XmlTree>>,
}

impl Document {
    /// Wrap the input ready for querying.
    ///
    /// A string is treated as an HTML document. Anything else is kept untouched and read through
    /// [`raw`](Self::raw).
    pub fn new(input: impl Into<Input>) -> Self {
        Self {
            input: input.into(),
            html: OnceCell::new(),
            xml: OnceCell::new(),
        }
    }

    /// The raw input, exactly as the crawler was given it: the string, or the parts. Use it to parse
    /// with anything else, or to read the parts of a multi-part input.
    pub fn raw(&self) -> &Input {
        &self.input
    }

    /// Filter the HTML document by a CSS selector.
    ///
    /// # Panics
    ///
    /// Panics when the input is not a string, or the selector is invalid, as PHP throws. Use
    /// [`try_filter`](Self::try_filter) to handle either.
    pub fn filter(&self, selector: &str) -> Nodes {
        self.try_filter(selector).unwrap_or_else(|error| panic!("{error}"))
    }

    /// Filter the HTML document by a CSS selector.
    ///
    /// # Errors
    ///
    /// Fails with a `Logic` error when the input is not a string, or the selector is invalid.
    pub fn try_filter(&self, selector: &str) -> Result<Nodes> {
        self.html_nodes()?.try_filter(selector)
    }

    /// Filter the input as XML instead. CSS selectors match elements by name, so `item` matches
    /// `<item>`, and `dc|creator` matches a prefixed one.
    ///
    /// # Panics
    ///
    /// Panics when the input is not a string, or the selector is invalid. Use
    /// [`try_filter_xml`](Self::try_filter_xml) to handle either.
    pub fn filter_xml(&self, selector: &str) -> Nodes {
        self.try_filter_xml(selector).unwrap_or_else(|error| panic!("{error}"))
    }

    /// Filter the input as XML instead.
    ///
    /// # Errors
    ///
    /// Fails with a `Logic` error when the input is not a string, or the selector is invalid.
    pub fn try_filter_xml(&self, selector: &str) -> Result<Nodes> {
        let text = self.text("filter()")?;

        // Built on the first call and kept for the later ones.
        let tree = self.xml.get_or_init(|| Rc::new(XmlTree::parse(text))).clone();
        let root = if tree.is_empty() { Vec::new() } else { vec![0] };

        Nodes {
            backing: Backing::Xml(tree),
            ids: root.into_iter().map(Id::Xml).collect(),
        }
        .try_filter(selector)
    }

    /// The full HTML of the document.
    ///
    /// # Panics
    ///
    /// Panics when the input is not a string. Use [`try_html`](Self::try_html) to handle it.
    pub fn html(&self) -> String {
        self.try_html().unwrap_or_else(|error| panic!("{error}"))
    }

    /// The full HTML of the document.
    ///
    /// # Errors
    ///
    /// Fails with a `Logic` error when the input is not a string.
    pub fn try_html(&self) -> Result<String> {
        Ok(self.parsed()?.root_element().html())
    }

    fn text(&self, method: &str) -> Result<&str> {
        self.input.as_text().ok_or_else(|| {
            Error::logic(format!(
                "{method} needs a string document; got {}. Use raw() for non-string input.",
                self.input.kind()
            ))
        })
    }

    fn parsed(&self) -> Result<Rc<Html>> {
        let text = self.text("filter()")?;

        Ok(self.html.get_or_init(|| Rc::new(Html::parse_document(text))).clone())
    }

    fn html_nodes(&self) -> Result<Nodes> {
        let html = self.parsed()?;
        let root = html.root_element().id();

        Ok(Nodes {
            backing: Backing::Html(html),
            ids: vec![Id::Html(root)],
        })
    }
}

#[derive(Clone)]
enum Backing {
    Html(Rc<Html>),
    Xml(Rc<XmlTree>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Id {
    Html(NodeId),
    Xml(usize),
}

/// A list of nodes of a document, to read or filter further: the equivalent of a Symfony
/// `DomCrawler` that holds nodes.
///
/// The reading methods work on the first node, as in Symfony: `text` is the text of the first match.
#[derive(Clone)]
pub struct Nodes {
    backing: Backing,
    ids: Vec<Id>,
}

impl Nodes {
    /// How many nodes there are.
    pub fn count(&self) -> usize {
        self.ids.len()
    }

    /// Whether there are no nodes.
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The nodes below these, themselves included, that match the selector.
    ///
    /// # Panics
    ///
    /// Panics when the selector is invalid. Use [`try_filter`](Self::try_filter) to handle it.
    pub fn filter(&self, selector: &str) -> Nodes {
        self.try_filter(selector).unwrap_or_else(|error| panic!("{error}"))
    }

    /// The nodes below these, themselves included, that match the selector.
    ///
    /// # Errors
    ///
    /// Fails with a `Logic` error when the selector is invalid.
    pub fn try_filter(&self, selector: &str) -> Result<Nodes> {
        let mut found: Vec<Id> = Vec::new();

        match &self.backing {
            Backing::Html(html) => {
                let selector = parse_html_selector(selector)?;

                for id in &self.ids {
                    let Id::Html(id) = id else { continue };
                    let Some(element) = element(html, *id) else { continue };

                    if selector.matches(&element) && !found.contains(&Id::Html(element.id())) {
                        found.push(Id::Html(element.id()));
                    }

                    for descendant in element.select(&selector) {
                        let id = Id::Html(descendant.id());

                        if !found.contains(&id) {
                            found.push(id);
                        }
                    }
                }
            }
            Backing::Xml(tree) => {
                let selector = XmlSelector::parse(selector)?;

                for id in &self.ids {
                    let Id::Xml(id) = id else { continue };

                    for matched in tree.select(&selector, *id) {
                        if !found.contains(&Id::Xml(matched)) {
                            found.push(Id::Xml(matched));
                        }
                    }
                }
            }
        }

        Ok(Nodes {
            backing: self.backing.clone(),
            ids: found,
        })
    }

    /// The first node.
    pub fn first(&self) -> Nodes {
        self.eq(0)
    }

    /// The last node.
    pub fn last(&self) -> Nodes {
        match self.ids.len() {
            0 => self.with(Vec::new()),
            length => self.eq(length - 1),
        }
    }

    /// The node at a position, or nothing.
    pub fn eq(&self, position: usize) -> Nodes {
        self.with(self.ids.get(position).copied().into_iter().collect())
    }

    /// Run a callback on every node, each as a list of its own, and collect what it returns.
    pub fn each<T>(&self, mut callback: impl FnMut(&Nodes) -> T) -> Vec<T> {
        self.ids.iter().map(|id| callback(&self.with(vec![*id]))).collect()
    }

    /// Like [`each`](Self::each), with the position of the node as well.
    pub fn each_indexed<T>(&self, mut callback: impl FnMut(&Nodes, usize) -> T) -> Vec<T> {
        self.ids
            .iter()
            .enumerate()
            .map(|(position, id)| callback(&self.with(vec![*id]), position))
            .collect()
    }

    /// The nodes the callback keeps.
    pub fn reduce(&self, mut keep: impl FnMut(&Nodes, usize) -> bool) -> Nodes {
        self.with(
            self.ids
                .iter()
                .enumerate()
                .filter(|(position, id)| keep(&self.with(vec![**id]), *position))
                .map(|(_, id)| *id)
                .collect(),
        )
    }

    /// The children elements of every node.
    pub fn children(&self) -> Nodes {
        let mut found: Vec<Id> = Vec::new();

        for id in &self.ids {
            let children: Vec<Id> = match (&self.backing, id) {
                (Backing::Html(html), Id::Html(id)) => element(html, *id)
                    .map(|element| element.child_elements().map(|child| Id::Html(child.id())).collect())
                    .unwrap_or_default(),
                (Backing::Xml(tree), Id::Xml(id)) => tree.children(*id).into_iter().map(Id::Xml).collect(),
                _ => Vec::new(),
            };

            for child in children {
                if !found.contains(&child) {
                    found.push(child);
                }
            }
        }

        self.with(found)
    }

    /// The parent elements of every node.
    pub fn parents(&self) -> Nodes {
        let mut found: Vec<Id> = Vec::new();

        for id in &self.ids {
            let parent = match (&self.backing, id) {
                (Backing::Html(html), Id::Html(id)) => element(html, *id)
                    .and_then(|element| element.parent())
                    .and_then(ElementRef::wrap)
                    .map(|parent| Id::Html(parent.id())),
                (Backing::Xml(tree), Id::Xml(id)) => tree.parent(*id).map(Id::Xml),
                _ => None,
            };

            if let Some(parent) = parent.filter(|parent| !found.contains(parent)) {
                found.push(parent);
            }
        }

        self.with(found)
    }

    /// The closest ancestor, or the node itself, that matches the selector.
    pub fn closest(&self, selector: &str) -> Nodes {
        let Some(first) = self.ids.first() else {
            return self.with(Vec::new());
        };

        match (&self.backing, first) {
            (Backing::Html(html), Id::Html(id)) => {
                let selector = parse_html_selector(selector).unwrap_or_else(|error| panic!("{error}"));
                let mut current = element(html, *id);

                while let Some(candidate) = current {
                    if selector.matches(&candidate) {
                        return self.with(vec![Id::Html(candidate.id())]);
                    }

                    current = candidate.parent().and_then(ElementRef::wrap);
                }

                self.with(Vec::new())
            }
            (Backing::Xml(tree), Id::Xml(id)) => {
                let selector = XmlSelector::parse(selector).unwrap_or_else(|error| panic!("{error}"));
                let mut current = Some(*id);

                while let Some(candidate) = current {
                    if tree.matches_selector(candidate, &selector) {
                        return self.with(vec![Id::Xml(candidate)]);
                    }

                    current = tree.parent(candidate);
                }

                self.with(Vec::new())
            }
            _ => self.with(Vec::new()),
        }
    }

    /// The text of the first node, with the whitespace collapsed, or `default` when there is no node.
    pub fn text(&self, default: &str) -> String {
        self.try_text().unwrap_or_else(|| default.to_owned())
    }

    /// The text of the first node, or `None` when there is no node.
    pub fn try_text(&self) -> Option<String> {
        let id = self.ids.first()?;

        Some(normalize_whitespace(&match (&self.backing, id) {
            (Backing::Html(html), Id::Html(id)) => element(html, *id)?.text().collect::<String>(),
            (Backing::Xml(tree), Id::Xml(id)) => tree.text_content(*id),
            _ => return None,
        }))
    }

    /// The text directly inside the first node, without its children's.
    pub fn inner_text(&self, default: &str) -> String {
        let text = self.ids.first().and_then(|id| match (&self.backing, id) {
            (Backing::Html(html), Id::Html(id)) => element(html, *id).map(|element| {
                element
                    .children()
                    .filter_map(|child| child.value().as_text().map(|text| text.to_string()))
                    .collect::<String>()
            }),
            (Backing::Xml(tree), Id::Xml(id)) => Some(tree.own_text(*id)),
            _ => None,
        });

        text.map_or_else(|| default.to_owned(), |text| normalize_whitespace(&text))
    }

    /// The HTML inside the first node, or `default` when there is no node.
    pub fn html(&self, default: &str) -> String {
        self.ids
            .first()
            .and_then(|id| match (&self.backing, id) {
                (Backing::Html(html), Id::Html(id)) => element(html, *id).map(|element| element.inner_html()),
                (Backing::Xml(tree), Id::Xml(id)) => Some(tree.inner_xml(*id)),
                _ => None,
            })
            .unwrap_or_else(|| default.to_owned())
    }

    /// The first node with its own markup.
    pub fn outer_html(&self) -> String {
        self.ids
            .first()
            .and_then(|id| match (&self.backing, id) {
                (Backing::Html(html), Id::Html(id)) => element(html, *id).map(|element| element.html()),
                (Backing::Xml(tree), Id::Xml(id)) => Some(tree.outer_xml(*id)),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// An attribute of the first node, or `None` when the node has none, or there is no node.
    pub fn attr(&self, name: &str) -> Option<String> {
        let id = self.ids.first()?;

        match (&self.backing, id) {
            (Backing::Html(html), Id::Html(id)) => element(html, *id)?.attr(name).map(str::to_owned),
            (Backing::Xml(tree), Id::Xml(id)) => tree.elements[*id]
                .attributes
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone()),
            _ => None,
        }
    }

    /// The name of the first node.
    pub fn node_name(&self) -> Option<String> {
        let id = self.ids.first()?;

        match (&self.backing, id) {
            (Backing::Html(html), Id::Html(id)) => element(html, *id).map(|element| element.value().name().to_owned()),
            (Backing::Xml(tree), Id::Xml(id)) => Some(tree.elements[*id].name.clone()),
            _ => None,
        }
    }

    /// For each node, the values of the attributes asked for. `_text` is the text of the node and
    /// `_name` its name. A node without an attribute gives an empty string.
    pub fn extract(&self, attributes: &[&str]) -> Vec<Vec<String>> {
        self.each(|node| {
            attributes
                .iter()
                .map(|attribute| match *attribute {
                    "_text" => node.text(""),
                    "_name" => node.node_name().unwrap_or_default(),
                    other => node.attr(other).unwrap_or_default(),
                })
                .collect()
        })
    }

    fn with(&self, ids: Vec<Id>) -> Nodes {
        Nodes {
            backing: self.backing.clone(),
            ids,
        }
    }
}

impl std::fmt::Debug for Nodes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Nodes").field("count", &self.ids.len()).finish()
    }
}

fn element(html: &Html, id: NodeId) -> Option<ElementRef<'_>> {
    html.tree.get(id).and_then(ElementRef::wrap)
}

fn parse_html_selector(selector: &str) -> Result<HtmlSelector> {
    HtmlSelector::parse(selector).map_err(|error| Error::logic(format!("Invalid CSS selector [{selector}]: {error}")))
}

/// Collapse runs of whitespace into one space and trim, as Symfony does when it reads text.
pub fn normalize_whitespace(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut space = false;

    for character in text.chars() {
        if matches!(character, ' ' | '\t' | '\n' | '\r' | '\x0B' | '\x0C') {
            space = true;
        } else {
            if space {
                normalized.push(' ');
            }

            space = false;
            normalized.push(character);
        }
    }

    // A trailing run is trimmed away, a leading one too: a space is only written before a character.
    normalized.trim_start_matches(' ').to_owned()
}

/// Turn the bytes of a page into text.
///
/// The charset comes from, in order: a byte order mark, the `Content-Type` header, a `<meta>`
/// declaration near the top, and then the bytes themselves: UTF-8 when they are valid, otherwise
/// Latin-1, as browsers read it.
pub fn decode_html(bytes: &[u8], content_type: Option<&str>) -> String {
    if let Some((encoding, _)) = encoding_rs::Encoding::for_bom(bytes) {
        return encoding.decode_with_bom_removal(bytes).0.into_owned();
    }

    let declared = content_type
        .and_then(charset_in)
        .or_else(|| charset_in(&String::from_utf8_lossy(&bytes[..bytes.len().min(4096)])))
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()));

    if let Some(encoding) = declared {
        return encoding.decode_without_bom_handling(bytes).0.into_owned();
    }

    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
    }
}

/// The value of the first `charset=` in a header or a piece of markup.
fn charset_in(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let start = lower.find("charset")? + "charset".len();
    let rest = lower[start..].trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.trim_start_matches(['"', '\'']);

    let label: String = rest
        .chars()
        .take_while(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | ':' | '.'))
        .collect();

    (!label.is_empty()).then_some(label)
}
