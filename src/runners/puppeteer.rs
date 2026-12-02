use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use async_trait::async_trait;
use base64::Engine as _;
use laravel::process::Process;
use serde_json::Value;

use super::{Runner, RunnerRequest, RunnerResult};
use crate::error::{Error, Result};

/// The Node packages the bundled `scraper.cjs` needs to run.
pub const REQUIRED_NODE_PACKAGES: [&str; 3] = ["puppeteer", "puppeteer-extra", "puppeteer-extra-plugin-stealth"];

/// The script the runner drives, the same file as the PHP package.
const SCRIPT: &str = include_str!("../../resources/scraper.cjs");

/// The dependency check runs once per process.
static DEPENDENCIES_VERIFIED: AtomicBool = AtomicBool::new(false);

/// Fetch with a headless Chrome, through a Node script.
///
/// It is the same driver as the PHP package, and speaks the same protocol: the arguments go to
/// `scraper.cjs` on the command line and it prints one JSON document. Rust has no Puppeteer, so the
/// runner needs Node and the packages `larascraper:install` installs, exactly as the PHP package
/// does.
///
/// The script is the `scraper.cjs` in the application's base path when there is one (publish it with
/// `larascraper:install --publish` to change it), and otherwise the one embedded in this crate,
/// written to `storage/larascraper/`.
#[derive(Debug, Clone, Default)]
pub struct PuppeteerRunner {
    node: Option<String>,
    script: Option<PathBuf>,
    skip_dependency_check: bool,
}

impl PuppeteerRunner {
    /// A runner that finds Node and the script on its own.
    pub fn new() -> Self {
        Self::default()
    }

    /// Run this Node binary instead of looking for one.
    #[must_use]
    pub fn node(mut self, binary: impl Into<String>) -> Self {
        self.node = Some(binary.into());

        self
    }

    /// Run this script instead of `scraper.cjs`.
    #[must_use]
    pub fn script(mut self, path: impl Into<PathBuf>) -> Self {
        self.script = Some(path.into());

        self
    }

    /// Do not check that the Node packages resolve before running.
    #[must_use]
    pub fn skip_dependency_check(mut self) -> Self {
        self.skip_dependency_check = true;

        self
    }

    /// The command line arguments of the Node script.
    ///
    /// Pure logic, so it can be checked without starting a browser: it is where the timeout was once
    /// lost, kept in a property that nobody read. Everything not configured is left out.
    pub fn arguments(request: &RunnerRequest) -> Vec<String> {
        let mut arguments = vec![
            format!("--url={}", request.url),
            format!("--timeout={}", request.timeout),
        ];

        if let Some(proxy) = request.proxy.as_deref().filter(|proxy| !proxy.is_empty()) {
            arguments.push(format!("--proxy={proxy}"));
        }

        if let Some(user) = request.user.as_deref().filter(|user| !user.is_empty()) {
            arguments.push(format!("--user={user}"));
        }

        if let Some(password) = request.password.as_deref().filter(|password| !password.is_empty()) {
            arguments.push(format!("--pass={password}"));
        }

        if let Some(agent) = request.user_agent.as_deref().filter(|agent| !agent.is_empty()) {
            arguments.push(format!("--ua={agent}"));
        }

        if !request.headers.is_empty() {
            let headers: serde_json::Map<String, Value> = request
                .headers
                .iter()
                .map(|(name, value)| (name.clone(), Value::String(value.clone())))
                .collect();

            arguments.push(format!("--headers={}", Value::Object(headers)));
        }

        if !request.actions.is_empty() {
            arguments.push(format!("--actions={}", Value::Array(request.actions.clone())));
        }

        arguments
    }

    /// Turn the JSON the script printed into a runner result.
    pub fn interpret(output: &str) -> RunnerResult {
        let Ok(Value::Object(result)) = serde_json::from_str::<Value>(output.trim()) else {
            return RunnerResult {
                success: false,
                status: 500,
                html: None,
                error: Some("Invalid JSON output from scraper.".to_owned()),
                ..RunnerResult::default()
            };
        };

        let text = |key: &str| result.get(key).and_then(Value::as_str).map(str::to_owned);

        RunnerResult {
            success: result.get("success").and_then(Value::as_bool).unwrap_or(false),
            status: result
                .get("status")
                .and_then(Value::as_u64)
                .and_then(|status| u16::try_from(status).ok())
                .unwrap_or(500),
            html: Some(text("html").unwrap_or_default()),
            error: text("error"),
            file: text("file").and_then(|encoded| base64::engine::general_purpose::STANDARD.decode(encoded).ok()),
            content_type: text("contentType"),
            cookies: result
                .get("cookies")
                .and_then(Value::as_object)
                .map(|cookies| {
                    cookies
                        .iter()
                        .filter_map(|(name, value)| value.as_str().map(|value| (name.clone(), value.to_owned())))
                        .collect()
                })
                .unwrap_or_default(),
            diagnostics: result
                .get("diagnostics")
                .and_then(Value::as_object)
                .map(|diagnostics| {
                    diagnostics
                        .iter()
                        .map(|(name, lines)| {
                            let lines = lines
                                .as_array()
                                .map(|lines| {
                                    lines
                                        .iter()
                                        .map(|line| line.as_str().map_or_else(|| line.to_string(), str::to_owned))
                                        .collect()
                                })
                                .unwrap_or_default();

                            (name.clone(), lines)
                        })
                        .collect::<BTreeMap<_, _>>()
                })
                .unwrap_or_default(),
        }
    }

    /// The Node binary: `node` when the shell finds it, otherwise whatever a login shell finds, which
    /// is where a Node installed through NVM lives.
    async fn node_binary(&self) -> Result<String> {
        if let Some(node) = &self.node {
            return Ok(node.clone());
        }

        let found = Process::new(["which", "node"]).run().await;

        if found
            .as_ref()
            .is_ok_and(|result| result.successful() && !result.output().trim().is_empty())
        {
            return Ok("node".to_owned());
        }

        let login = Process::new(["bash", "-l", "-c", "which node"]).run().await?;
        let binary = login.output().trim().to_owned();

        if binary.is_empty() {
            return Ok("node".to_owned());
        }

        if !std::path::Path::new(&binary).is_file() {
            return Err(Error::Other(laravel::Error::msg(format!(
                "Node binary not found or not executable: {binary}"
            ))));
        }

        Ok(binary)
    }

    /// The script to run, written out from the embedded copy when the application has none.
    fn script_path(&self) -> Result<PathBuf> {
        if let Some(script) = &self.script {
            return Ok(script.clone());
        }

        let app = &laravel::config().app;
        let published = app.base_path.join("scraper.cjs");

        if published.is_file() {
            return Ok(published);
        }

        let path = app.storage_path("larascraper/scraper.cjs");

        if std::fs::read_to_string(&path).ok().as_deref() != Some(SCRIPT) {
            if let Some(directory) = path.parent() {
                std::fs::create_dir_all(directory).map_err(laravel::Error::from)?;
            }

            std::fs::write(&path, SCRIPT).map_err(laravel::Error::from)?;
        }

        Ok(path)
    }

    /// Ensure the Node packages `scraper.cjs` requires are installed.
    ///
    /// The script requires them from the project's `node_modules`. If they are missing it fails with
    /// an opaque "no output" error, so this checks up front and says what to run instead. The
    /// resolution is anchored at the script, which matches how the script resolves at runtime.
    async fn ensure_node_dependencies(&self, node: &str, script: &std::path::Path) -> Result<()> {
        if self.skip_dependency_check || DEPENDENCIES_VERIFIED.load(Ordering::Relaxed) {
            return Ok(());
        }

        let packages = serde_json::to_string(&REQUIRED_NODE_PACKAGES).unwrap_or_default();
        let script_json = serde_json::to_string(&script.to_string_lossy()).unwrap_or_default();
        let check = format!(
            "const{{createRequire}}=require(\"module\");const r=createRequire({script_json});{packages}.forEach(p=>r.resolve(p));"
        );

        let result = Process::new([node, "-e", &check]).run().await?;

        if !result.successful() {
            let install = format!("npm install {}", REQUIRED_NODE_PACKAGES.join(" "));
            let detail = format!("{}{}", result.output(), result.error_output());

            return Err(Error::Other(laravel::Error::msg(format!(
                "Larascraper: the required Node packages are not installed.\nRun:\n    {install}\nor:\n    cargo run -- larascraper:install\nNode error: {}",
                detail.trim()
            ))));
        }

        DEPENDENCIES_VERIFIED.store(true, Ordering::Relaxed);

        Ok(())
    }
}

#[async_trait]
impl Runner for PuppeteerRunner {
    /// The browser driver cannot carry outbound cookies yet, so a shared session threaded through it
    /// is a documented no-op.
    fn supports_cookies(&self) -> bool {
        false
    }

    /// The browser driver only navigates with `GET`, takes no request body and no explicit cookies.
    /// Asking for any of them is a loud, deliberate error so the limitation is never silently
    /// ignored.
    fn validate(&self, request: &RunnerRequest) -> Result<()> {
        if !request.method.eq_ignore_ascii_case("GET") {
            return Err(Error::logic(
                "The \"browser\" driver only supports GET navigation. \
                 Use the \"http\" driver for POST/PUT/PATCH/DELETE requests.",
            ));
        }

        let has_body = match &request.body {
            None | Some(Value::Null) => false,
            Some(Value::Array(items)) => !items.is_empty(),
            Some(Value::Object(map)) => !map.is_empty(),
            Some(Value::String(text)) => !text.is_empty(),
            Some(Value::Bool(flag)) => *flag,
            Some(Value::Number(_)) => true,
        };

        if has_body {
            return Err(Error::logic(
                "The \"browser\" driver does not support request bodies. Use the \"http\" driver.",
            ));
        }

        if !request.cookies.is_empty() {
            return Err(Error::logic(
                "Cookies are only supported by the \"http\" driver for now.",
            ));
        }

        Ok(())
    }

    async fn run(&self, request: &RunnerRequest) -> Result<RunnerResult> {
        let script = self.script_path()?;
        let node = self.node_binary().await?;

        self.ensure_node_dependencies(&node, &script).await?;

        let mut command = vec![node, script.to_string_lossy().into_owned()];

        command.extend(Self::arguments(request));

        let result = Process::new(command).forever().run().await?;
        let output = result.output();

        if output.trim().is_empty() {
            return Err(Error::Other(laravel::Error::msg(
                "Scraper failed to return any output.",
            )));
        }

        Ok(Self::interpret(&output))
    }
}
