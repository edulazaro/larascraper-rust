//! An XML document and a small CSS selector engine over it.
//!
//! The `scraper` crate parses HTML, and an HTML parser is the wrong tool for a feed: `<link>` is a
//! void element, CDATA becomes a comment, and names fold to lower case. So `filter_xml` parses with
//! `roxmltree`, copies the document into an owned tree, and matches the CSS selectors Symfony turns
//! into XPath: types, `*`, classes, ids, attribute tests, the four combinators and a few structural
//! pseudo classes.

use crate::error::{Error, Result};

/// An element of an XML document.
#[derive(Debug, Clone)]
pub struct XmlElement {
    pub(crate) name: String,
    pub(crate) prefix: Option<String>,
    pub(crate) attributes: Vec<(String, String)>,
    pub(crate) children: Vec<XmlChild>,
    pub(crate) parent: Option<usize>,
}

/// A child of an element: another element, or text.
#[derive(Debug, Clone)]
pub enum XmlChild {
    /// The index of an element.
    Element(usize),
    /// A run of text, entities already decoded.
    Text(String),
}

/// A parsed XML document, as an arena of elements. The first element is the root.
#[derive(Debug, Clone, Default)]
pub struct XmlTree {
    pub(crate) elements: Vec<XmlElement>,
}

impl XmlTree {
    /// Parse a document. A document that is not well formed yields an empty tree, as it yields an
    /// empty crawler in Symfony.
    pub fn parse(input: &str) -> Self {
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        };

        let Ok(document) = roxmltree::Document::parse_with_options(input.trim_start_matches('\u{feff}'), options)
        else {
            return Self::default();
        };

        let mut tree = Self::default();

        tree.copy(document.root_element(), None);

        tree
    }

    fn copy(&mut self, node: roxmltree::Node<'_, '_>, parent: Option<usize>) -> usize {
        let index = self.elements.len();

        let prefix = node
            .tag_name()
            .namespace()
            .and_then(|namespace| node.lookup_prefix(namespace))
            .filter(|prefix| !prefix.is_empty())
            .map(str::to_owned);

        self.elements.push(XmlElement {
            name: node.tag_name().name().to_owned(),
            prefix,
            attributes: node
                .attributes()
                .map(|attribute| {
                    let name = match attribute
                        .namespace()
                        .and_then(|namespace| node.lookup_prefix(namespace))
                    {
                        Some(prefix) if !prefix.is_empty() => format!("{prefix}:{}", attribute.name()),
                        _ => attribute.name().to_owned(),
                    };

                    (name, attribute.value().to_owned())
                })
                .collect(),
            children: Vec::new(),
            parent,
        });

        for child in node.children() {
            if child.is_element() {
                let id = self.copy(child, Some(index));

                self.elements[index].children.push(XmlChild::Element(id));
            } else if child.is_text()
                && let Some(text) = child.text()
            {
                self.elements[index].children.push(XmlChild::Text(text.to_owned()));
            }
        }

        index
    }

    /// Whether the document has no elements.
    pub fn is_empty(&self) -> bool {
        self.elements.is_empty()
    }

    /// The text of an element and everything below it.
    pub fn text_content(&self, element: usize) -> String {
        let mut text = String::new();

        self.collect_text(element, &mut text);

        text
    }

    fn collect_text(&self, element: usize, into: &mut String) {
        for child in &self.elements[element].children {
            match child {
                XmlChild::Text(text) => into.push_str(text),
                XmlChild::Element(id) => self.collect_text(*id, into),
            }
        }
    }

    /// The text directly inside an element, without its children's.
    pub fn own_text(&self, element: usize) -> String {
        self.elements[element]
            .children
            .iter()
            .filter_map(|child| match child {
                XmlChild::Text(text) => Some(text.as_str()),
                XmlChild::Element(_) => None,
            })
            .collect()
    }

    /// The markup inside an element.
    pub fn inner_xml(&self, element: usize) -> String {
        let mut xml = String::new();

        for child in &self.elements[element].children {
            match child {
                XmlChild::Text(text) => xml.push_str(&escape(text)),
                XmlChild::Element(id) => xml.push_str(&self.outer_xml(*id)),
            }
        }

        xml
    }

    /// An element with its markup.
    pub fn outer_xml(&self, element: usize) -> String {
        let node = &self.elements[element];
        let name = qualified(node);
        let mut xml = format!("<{name}");

        for (attribute, value) in &node.attributes {
            xml.push_str(&format!(" {attribute}=\"{}\"", escape(value).replace('"', "&quot;")));
        }

        if node.children.is_empty() {
            xml.push_str("/>");
        } else {
            xml.push('>');
            xml.push_str(&self.inner_xml(element));
            xml.push_str(&format!("</{name}>"));
        }

        xml
    }

    /// The elements below `context`, itself included, in document order.
    pub fn descendants_or_self(&self, context: usize) -> Vec<usize> {
        let mut found = Vec::new();
        let mut stack = vec![context];

        while let Some(current) = stack.pop() {
            found.push(current);
            stack.extend(self.element_children(current).into_iter().rev());
        }

        found
    }

    fn element_children(&self, element: usize) -> Vec<usize> {
        self.elements[element]
            .children
            .iter()
            .filter_map(|child| match child {
                XmlChild::Element(id) => Some(*id),
                XmlChild::Text(_) => None,
            })
            .collect()
    }

    fn siblings_of(&self, element: usize) -> Vec<usize> {
        match self.elements[element].parent {
            Some(parent) => self.element_children(parent),
            None => vec![element],
        }
    }

    /// The child elements of an element.
    pub fn children(&self, element: usize) -> Vec<usize> {
        self.element_children(element)
    }

    /// The parent element.
    pub fn parent(&self, element: usize) -> Option<usize> {
        self.elements[element].parent
    }

    /// The elements of `context` and below that match the selector.
    pub fn select(&self, selector: &Selector, context: usize) -> Vec<usize> {
        self.descendants_or_self(context)
            .into_iter()
            .filter(|element| {
                selector
                    .alternatives
                    .iter()
                    .any(|complex| self.matches(*element, complex))
            })
            .collect()
    }

    /// Whether an element matches any alternative of a selector.
    pub fn matches_selector(&self, element: usize, selector: &Selector) -> bool {
        selector
            .alternatives
            .iter()
            .any(|complex| self.matches(element, complex))
    }

    fn matches(&self, element: usize, complex: &Complex) -> bool {
        self.matches_from(element, complex, complex.steps.len() - 1)
    }

    fn matches_from(&self, element: usize, complex: &Complex, step: usize) -> bool {
        let (combinator, compound) = &complex.steps[step];

        if !self.matches_compound(element, compound) {
            return false;
        }

        if step == 0 {
            return true;
        }

        match combinator {
            Combinator::Descendant => {
                let mut ancestor = self.elements[element].parent;

                while let Some(candidate) = ancestor {
                    if self.matches_from(candidate, complex, step - 1) {
                        return true;
                    }

                    ancestor = self.elements[candidate].parent;
                }

                false
            }
            Combinator::Child => self.elements[element]
                .parent
                .is_some_and(|parent| self.matches_from(parent, complex, step - 1)),
            Combinator::Adjacent => {
                let siblings = self.siblings_of(element);
                let position = siblings.iter().position(|sibling| *sibling == element).unwrap_or(0);

                position > 0 && self.matches_from(siblings[position - 1], complex, step - 1)
            }
            Combinator::Sibling => {
                let siblings = self.siblings_of(element);
                let position = siblings.iter().position(|sibling| *sibling == element).unwrap_or(0);

                siblings[..position]
                    .iter()
                    .any(|earlier| self.matches_from(*earlier, complex, step - 1))
            }
        }
    }

    fn matches_compound(&self, element: usize, compound: &Compound) -> bool {
        let node = &self.elements[element];

        if let Some(name) = &compound.name
            && name != "*"
            && *name != node.name
        {
            return false;
        }

        if let Some(namespace) = &compound.namespace {
            let matches = match namespace.as_str() {
                "*" => true,
                "" => node.prefix.is_none(),
                prefix => node.prefix.as_deref() == Some(prefix),
            };

            if !matches {
                return false;
            }
        }

        compound.tests.iter().all(|test| self.passes(element, test))
    }

    fn passes(&self, element: usize, test: &Test) -> bool {
        let node = &self.elements[element];
        let attribute = |name: &str| {
            node.attributes
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };

        match test {
            Test::Id(id) => attribute("id") == Some(id.as_str()),
            Test::Class(class) => {
                attribute("class").is_some_and(|classes| classes.split_whitespace().any(|item| item == class))
            }
            Test::Attribute {
                name,
                operator,
                value,
                insensitive,
            } => {
                let Some(actual) = attribute(name) else {
                    return false;
                };

                let (actual, value) = if *insensitive {
                    (actual.to_lowercase(), value.to_lowercase())
                } else {
                    (actual.to_owned(), value.clone())
                };

                match operator {
                    Operator::Exists => true,
                    Operator::Equals => actual == value,
                    Operator::Includes => actual.split_whitespace().any(|item| item == value),
                    Operator::DashMatch => actual == value || actual.starts_with(&format!("{value}-")),
                    Operator::Prefix => !value.is_empty() && actual.starts_with(&value),
                    Operator::Suffix => !value.is_empty() && actual.ends_with(&value),
                    Operator::Substring => !value.is_empty() && actual.contains(&value),
                }
            }
            Test::FirstChild => self.siblings_of(element).first() == Some(&element),
            Test::LastChild => self.siblings_of(element).last() == Some(&element),
            Test::OnlyChild => self.siblings_of(element).len() == 1,
            Test::Empty => node.children.is_empty(),
            Test::NthChild { a, b } => {
                let position = self
                    .siblings_of(element)
                    .iter()
                    .position(|sibling| *sibling == element)
                    .unwrap_or(0)
                    + 1;

                nth(position as i64, *a, *b)
            }
            Test::Not(compound) => !self.matches_compound(element, compound),
        }
    }
}

fn nth(position: i64, a: i64, b: i64) -> bool {
    if a == 0 {
        return position == b;
    }

    let offset = position - b;

    offset % a == 0 && offset / a >= 0
}

fn qualified(node: &XmlElement) -> String {
    match &node.prefix {
        Some(prefix) => format!("{prefix}:{}", node.name),
        None => node.name.clone(),
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A parsed CSS selector list.
#[derive(Debug, Clone)]
pub struct Selector {
    alternatives: Vec<Complex>,
}

#[derive(Debug, Clone)]
struct Complex {
    /// Each compound with the combinator that joins it to the one before.
    steps: Vec<(Combinator, Compound)>,
}

#[derive(Debug, Clone, Copy)]
enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

#[derive(Debug, Clone, Default)]
struct Compound {
    namespace: Option<String>,
    name: Option<String>,
    tests: Vec<Test>,
}

#[derive(Debug, Clone, Copy)]
enum Operator {
    Exists,
    Equals,
    Includes,
    DashMatch,
    Prefix,
    Suffix,
    Substring,
}

#[derive(Debug, Clone)]
enum Test {
    Id(String),
    Class(String),
    Attribute {
        name: String,
        operator: Operator,
        value: String,
        insensitive: bool,
    },
    FirstChild,
    LastChild,
    OnlyChild,
    Empty,
    NthChild {
        a: i64,
        b: i64,
    },
    Not(Box<Compound>),
}

impl Selector {
    /// Parse a selector list such as `item > title, entry`.
    ///
    /// # Errors
    ///
    /// Fails with a `Logic` error naming the selector when it cannot be parsed.
    pub fn parse(source: &str) -> Result<Self> {
        let mut parser = Parser {
            characters: source.chars().collect(),
            position: 0,
        };

        parser
            .list()
            .map_err(|reason| Error::logic(format!("Invalid CSS selector [{source}]: {reason}")))
    }
}

struct Parser {
    characters: Vec<char>,
    position: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.characters.get(self.position).copied()
    }

    fn eat(&mut self, expected: char) -> bool {
        if self.peek() == Some(expected) {
            self.position += 1;

            true
        } else {
            false
        }
    }

    fn skip_space(&mut self) -> bool {
        let start = self.position;

        while self.peek().is_some_and(char::is_whitespace) {
            self.position += 1;
        }

        self.position > start
    }

    fn list(&mut self) -> std::result::Result<Selector, String> {
        let mut alternatives = Vec::new();

        loop {
            self.skip_space();
            alternatives.push(self.complex()?);
            self.skip_space();

            if !self.eat(',') {
                break;
            }
        }

        if self.position < self.characters.len() {
            return Err(format!("unexpected [{}]", self.characters[self.position]));
        }

        Ok(Selector { alternatives })
    }

    fn complex(&mut self) -> std::result::Result<Complex, String> {
        let mut steps = vec![(Combinator::Descendant, self.compound()?)];

        loop {
            let spaced = self.skip_space();

            let combinator = match self.peek() {
                Some('>') => Some(Combinator::Child),
                Some('+') => Some(Combinator::Adjacent),
                Some('~') => Some(Combinator::Sibling),
                _ => None,
            };

            let combinator = if let Some(combinator) = combinator {
                self.position += 1;
                self.skip_space();

                combinator
            } else if spaced && !matches!(self.peek(), None | Some(',') | Some(')')) {
                Combinator::Descendant
            } else {
                break;
            };

            steps.push((combinator, self.compound()?));
        }

        Ok(Complex { steps })
    }

    fn identifier(&mut self) -> String {
        let mut name = String::new();

        while let Some(character) = self.peek() {
            if character.is_alphanumeric() || matches!(character, '-' | '_') || !character.is_ascii() {
                name.push(character);
                self.position += 1;
            } else if character == '\\' && self.position + 1 < self.characters.len() {
                name.push(self.characters[self.position + 1]);
                self.position += 2;
            } else {
                break;
            }
        }

        name
    }

    fn compound(&mut self) -> std::result::Result<Compound, String> {
        let mut compound = Compound::default();
        let start = self.position;

        // A type, with an optional namespace: `item`, `*`, `dc|creator`, `*|title`.
        let first = if self.eat('*') {
            Some("*".to_owned())
        } else {
            Some(self.identifier()).filter(|name| !name.is_empty())
        };

        if self.peek() == Some('|') && self.characters.get(self.position + 1) != Some(&'=') {
            self.position += 1;
            compound.namespace = Some(first.clone().unwrap_or_default());

            compound.name = if self.eat('*') {
                Some("*".to_owned())
            } else {
                Some(self.identifier()).filter(|name| !name.is_empty())
            };
        } else if first.is_none() && self.peek() == Some('|') {
            // `|name`: no namespace.
            self.position += 1;
            compound.namespace = Some(String::new());
            compound.name = Some(self.identifier());
        } else {
            compound.name = first;
        }

        loop {
            match self.peek() {
                Some('#') => {
                    self.position += 1;
                    compound.tests.push(Test::Id(self.identifier()));
                }
                Some('.') => {
                    self.position += 1;
                    compound.tests.push(Test::Class(self.identifier()));
                }
                Some('[') => {
                    self.position += 1;
                    compound.tests.push(self.attribute()?);
                }
                Some(':') => {
                    self.position += 1;
                    compound.tests.push(self.pseudo()?);
                }
                _ => break,
            }
        }

        if self.position == start {
            return Err(match self.peek() {
                Some(character) => format!("unexpected [{character}]"),
                None => "unexpected end".to_owned(),
            });
        }

        Ok(compound)
    }

    fn attribute(&mut self) -> std::result::Result<Test, String> {
        self.skip_space();

        let mut name = self.identifier();

        // `xlink|href` and `xml:lang` both name an attribute with a prefix.
        if (self.peek() == Some('|') && self.characters.get(self.position + 1) != Some(&'='))
            || self.peek() == Some(':')
        {
            self.position += 1;
            name = format!("{name}:{}", self.identifier());
        }

        self.skip_space();

        let operator = match self.peek() {
            Some(']') => {
                self.position += 1;

                return Ok(Test::Attribute {
                    name,
                    operator: Operator::Exists,
                    value: String::new(),
                    insensitive: false,
                });
            }
            Some('=') => {
                self.position += 1;
                Operator::Equals
            }
            Some(symbol @ ('~' | '|' | '^' | '$' | '*')) => {
                self.position += 1;

                if !self.eat('=') {
                    return Err("expected [=] in an attribute test".to_owned());
                }

                match symbol {
                    '~' => Operator::Includes,
                    '|' => Operator::DashMatch,
                    '^' => Operator::Prefix,
                    '$' => Operator::Suffix,
                    _ => Operator::Substring,
                }
            }
            _ => return Err("malformed attribute test".to_owned()),
        };

        self.skip_space();

        let value = match self.peek() {
            Some(quote @ ('"' | '\'')) => {
                self.position += 1;

                let mut value = String::new();

                while let Some(character) = self.peek() {
                    self.position += 1;

                    if character == quote {
                        break;
                    }

                    value.push(character);
                }

                value
            }
            _ => self.identifier(),
        };

        self.skip_space();

        let insensitive = matches!(self.peek(), Some('i' | 'I'));

        if insensitive {
            self.position += 1;
            self.skip_space();
        }

        if !self.eat(']') {
            return Err("expected [\\]]".to_owned());
        }

        Ok(Test::Attribute {
            name,
            operator,
            value,
            insensitive,
        })
    }

    fn pseudo(&mut self) -> std::result::Result<Test, String> {
        let name = self.identifier().to_lowercase();

        match name.as_str() {
            "first-child" => Ok(Test::FirstChild),
            "last-child" => Ok(Test::LastChild),
            "only-child" => Ok(Test::OnlyChild),
            "empty" => Ok(Test::Empty),
            "nth-child" => {
                if !self.eat('(') {
                    return Err("expected [(] after nth-child".to_owned());
                }

                let mut expression = String::new();

                while let Some(character) = self.peek() {
                    self.position += 1;

                    if character == ')' {
                        break;
                    }

                    expression.push(character);
                }

                let (a, b) = parse_nth(&expression)?;

                Ok(Test::NthChild { a, b })
            }
            "not" => {
                if !self.eat('(') {
                    return Err("expected [(] after not".to_owned());
                }

                self.skip_space();

                let inner = self.compound()?;

                self.skip_space();

                if !self.eat(')') {
                    return Err("expected [)]".to_owned());
                }

                Ok(Test::Not(Box::new(inner)))
            }
            other => Err(format!("unsupported pseudo class [:{other}]")),
        }
    }
}

fn parse_nth(expression: &str) -> std::result::Result<(i64, i64), String> {
    let expression: String = expression
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_lowercase();

    match expression.as_str() {
        "odd" => return Ok((2, 1)),
        "even" => return Ok((2, 0)),
        _ => {}
    }

    let invalid = || format!("invalid nth-child expression [{expression}]");

    if let Some(position) = expression.find('n') {
        let a = match &expression[..position] {
            "" | "+" => 1,
            "-" => -1,
            digits => digits.parse::<i64>().map_err(|_| invalid())?,
        };

        let rest = &expression[position + 1..];
        let b = if rest.is_empty() {
            0
        } else {
            rest.trim_start_matches('+').parse::<i64>().map_err(|_| invalid())?
        };

        Ok((a, b))
    } else {
        Ok((0, expression.parse::<i64>().map_err(|_| invalid())?))
    }
}
