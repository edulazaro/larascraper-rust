//! The Artisan commands of the PHP package: `larascraper:install`, `make:scraper` and `list:scrapers`.

use std::path::{Path, PathBuf};

use laravel::console::{Console, command};
use laravel::process::Process;

/// The Node packages the bundled `scraper.cjs` needs to run.
const NODE_PACKAGES: [&str; 3] = ["puppeteer", "puppeteer-extra", "puppeteer-extra-plugin-stealth"];

/// Optional Node packages for the OCR captcha solver, installed only with `--captcha`.
const CAPTCHA_PACKAGES: [&str; 2] = ["tesseract.js", "jimp"];

/// The script the browser driver runs, to publish and customize.
const SCRIPT: &str = include_str!("../resources/scraper.cjs");

/// The stub `make:scraper` writes.
const STUB: &str = include_str!("../resources/scraper.stub");

fn base_path() -> PathBuf {
    laravel::config().app.base_path.clone()
}

/// Install the Node packages and the Chrome binary Puppeteer needs, and optionally publish
/// `scraper.cjs`.
#[command("larascraper:install")]
pub async fn install(
    /// Skip installing the Node packages, only show the command.
    #[arg(long)]
    no_npm: bool,
    /// Skip downloading the Chrome binary, such as when a system Chrome is set in
    /// `PUPPETEER_EXECUTABLE_PATH`.
    #[arg(long)]
    no_browser: bool,
    /// Also install the optional OCR packages (`tesseract.js`, `jimp`) for `solve_captcha()`.
    #[arg(long)]
    captcha: bool,
    /// Also publish `scraper.cjs` to the project root.
    #[arg(long)]
    publish: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let packages = NODE_PACKAGES.join(" ");
    let base = base_path();

    if publish {
        console.info("Publishing scraper.cjs ...");

        std::fs::write(base.join("scraper.cjs"), SCRIPT)?;
    }

    // 1. Node packages.
    if no_npm {
        console.warn("Skipping npm install. Install the Node packages manually:");
        console.line(format!("    npm install {packages}"));
    } else {
        console.info(format!("Installing Node packages: {packages}"));

        let mut command = vec!["npm", "install"];

        command.extend(NODE_PACKAGES);

        if !passthru(&command, &base).await? {
            console.error("npm install failed. Run it manually:");
            console.line(format!("    npm install {packages}"));

            return Ok(1);
        }
    }

    // 2. Optional OCR packages for the captcha solver. Kept out of the default install so projects
    //    that do not solve captchas do not pull tesseract.js and jimp, which are several MB.
    if captcha && !no_npm {
        let ocr = CAPTCHA_PACKAGES.join(" ");

        console.info(format!("Installing OCR packages for solve_captcha(): {ocr}"));

        let mut command = vec!["npm", "install"];

        command.extend(CAPTCHA_PACKAGES);

        if !passthru(&command, &base).await? {
            console.error("OCR package install failed. Run it manually:");
            console.line(format!("    npm install {ocr}"));

            return Ok(1);
        }
    }

    // 3. The Chrome binary. Puppeteer needs it, but its postinstall download is skipped when the
    //    packages are already present, such as a node_modules mounted into a container, so it is
    //    installed explicitly here.
    if no_browser {
        console.warn("Skipping the Chrome download (--no-browser). Make sure a browser is available,");
        console.line("    e.g. set PUPPETEER_EXECUTABLE_PATH, or run: npx puppeteer browsers install chrome");
    } else {
        console.info("Installing the Chrome binary Puppeteer needs ...");

        if !passthru(&["npx", "--yes", "puppeteer", "browsers", "install", "chrome"], &base).await? {
            console.error("Chrome install failed. Run it manually:");
            console.line("    npx puppeteer browsers install chrome");

            return Ok(1);
        }
    }

    console.new_line();
    console.info("Larascraper installed. The Puppeteer scraper is ready to run.");

    Ok(0)
}

/// Run a command in `directory`, showing its output as it goes. Whether it succeeded.
async fn passthru(command: &[&str], directory: &Path) -> laravel::Result<bool> {
    match Process::new(command.iter().copied())
        .path(directory)
        .forever()
        .run()
        .await
    {
        Ok(result) => Ok(result.successful()),
        Err(error) if error.downcast_ref::<std::io::Error>().is_some() => Ok(false),
        Err(error) => Err(error),
    }
}

/// Create a new Scraper class in `src/scrapers`.
#[command("make:scraper")]
pub async fn make_scraper(
    /// The name of the scraper, such as `BikeScraper`. A path such as `shops/BikeScraper` makes a
    /// folder.
    name: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let segments: Vec<&str> = name.split(['/', '\\']).filter(|segment| !segment.is_empty()).collect();

    let Some((class, folders)) = segments.split_last() else {
        console.error("Not enough arguments (missing: \"name\").");

        return Ok(1);
    };

    let class = studly(class);
    let mut path = base_path().join("src").join("scrapers");

    for folder in folders {
        path.push(snake(folder));
    }

    path.push(format!("{}.rs", snake(&class)));

    if path.exists() {
        console.error("Scraper already exists.");

        return Ok(1);
    }

    if let Some(directory) = path.parent() {
        std::fs::create_dir_all(directory)?;
    }

    std::fs::write(&path, STUB.replace("{{ class }}", &class))?;

    console.success(format!("Scraper [{}] created successfully.", path.display()));
    console.line(format!(
        "  Declare it in src/scrapers/mod.rs with `pub mod {};`",
        snake(&class)
    ));

    Ok(0)
}

/// List all registered scrapers, including subfolders.
#[command("list:scrapers")]
pub async fn list_scrapers(console: &mut Console) -> laravel::Result<u8> {
    let scrapers = base_path().join("src").join("scrapers");

    if !scrapers.exists() {
        console.error(format!("No scrapers found in {}", scrapers.display()));

        return Ok(0);
    }

    let mut files = Vec::new();

    collect(&scrapers, &mut files);
    files.sort();

    let files: Vec<PathBuf> = files
        .into_iter()
        .filter(|file| file.file_name().and_then(|name| name.to_str()) != Some("mod.rs"))
        .collect();

    if files.is_empty() {
        console.warn(format!("No scraper files found in {}.", scrapers.display()));

        return Ok(0);
    }

    console.info("Available Scrapers:");

    for file in files {
        let relative = file.strip_prefix(&scrapers).unwrap_or(&file).with_extension("");
        let module = relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("::");

        console.line(format!("- scrapers::{module}"));
    }

    Ok(0)
}

fn collect(directory: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };

    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();

        if path.is_dir() {
            collect(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}

/// `bike_scraper` and `bike-scraper` become `BikeScraper`.
fn studly(name: &str) -> String {
    if !name.contains(['_', '-', ' ']) {
        return name.to_owned();
    }

    name.split(['_', '-', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut characters = word.chars();

            characters
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + characters.as_str())
                .unwrap_or_default()
        })
        .collect()
}

/// `BikeScraper` becomes `bike_scraper`.
fn snake(name: &str) -> String {
    let mut snake = String::new();

    for (index, character) in name.chars().enumerate() {
        if character.is_uppercase() {
            if index > 0 && !snake.ends_with('_') {
                snake.push('_');
            }

            snake.extend(character.to_lowercase());
        } else if matches!(character, '-' | ' ') {
            snake.push('_');
        } else {
            snake.push(character);
        }
    }

    snake
}
