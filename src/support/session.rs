use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

/// A shared cookie jar threaded through a whole crawl.
///
/// A scraper is session aware but does not own the jar: one `Session` is created once, by a spider
/// or by a caller, and handed to every scraper with `use_session`, so a sequence of requests keeps a
/// single accumulating set of cookies. Cloning a `Session` shares the jar, as passing the object
/// does in PHP.
///
/// Cookies are held per host, so two hosts never leak into each other. The jar is deliberately kept
/// off `ScraperResponse`: cookies are transport state, never scrape data.
#[derive(Debug, Clone, Default)]
pub struct Session {
    cookies: Arc<Mutex<BTreeMap<String, BTreeMap<String, String>>>>,
}

impl Session {
    /// An empty jar.
    pub fn new() -> Self {
        Self::default()
    }

    /// The cookies known for a host, as a name to value map.
    pub fn cookies_for(&self, host: &str) -> BTreeMap<String, String> {
        self.lock().get(host).cloned().unwrap_or_default()
    }

    /// Merge cookies into a host's bucket, last one wins on a name collision.
    ///
    /// An empty map is a no-op: it neither clears nor creates a bucket.
    pub fn store(&self, host: &str, cookies: &BTreeMap<String, String>) {
        if cookies.is_empty() {
            return;
        }

        self.lock()
            .entry(host.to_owned())
            .or_default()
            .extend(cookies.iter().map(|(name, value)| (name.clone(), value.clone())));
    }

    /// The whole jar, keyed by host then cookie name.
    pub fn all(&self) -> BTreeMap<String, BTreeMap<String, String>> {
        self.lock().clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, BTreeMap<String, String>>> {
        self.cookies.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
