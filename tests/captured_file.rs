mod common;

use larascraper::{CapturedFile, Error, LarascraperConfig};
use laravel::http::client;
use laravel::process::{self, Invocation};
use laravel::testing::prelude::*;
use serde_json::json;

use common::{configure, create};

fn pdf() -> CapturedFile {
    CapturedFile::new(b"%PDF-1.4 fake".to_vec(), Some("application/pdf".to_owned()))
}

#[test]
fn bytes_size_and_content_type() {
    let file = pdf();

    assert_eq!(file.bytes(), b"%PDF-1.4 fake");
    assert_eq!(file.size(), 13);
    assert_eq!(file.content_type(), Some("application/pdf"));
    assert_eq!(CapturedFile::new(Vec::new(), None).content_type(), None);
}

#[test]
fn save_writes_the_bytes_and_returns_the_path() {
    let path = std::env::temp_dir().join(format!("larascraper-{}.pdf", std::process::id()));
    let saved = pdf().save(&path).expect("saved");

    assert_eq!(saved, path);
    assert_eq!(std::fs::read(&path).expect("read back"), b"%PDF-1.4 fake");

    let _ = std::fs::remove_file(path);
}

#[laravel::test(app = create)]
async fn text_and_vision_return_empty_on_empty_bytes(_app: Application) -> larascraper::Result<()> {
    let processes = process::fake().prevent_stray_processes();
    let empty = CapturedFile::new(Vec::new(), None);

    assert_eq!(empty.text().await?, "");
    assert_eq!(empty.vision().await?, "");
    assert_eq!(empty.vision_with("tesseract").await?, "");

    processes.assert_nothing_ran();

    Ok(())
}

#[laravel::test(app = create)]
async fn an_unknown_engine_is_a_clear_error(_app: Application) {
    let text = pdf().text_with("magic").await.expect_err("unknown");

    assert!(matches!(text, Error::Logic(_)));
    assert_eq!(text.to_string(), "Unknown text engine [magic]. Use gs or poppler.");

    let smalot = pdf().text_with("smalot").await.expect_err("a PHP library");

    assert!(smalot.to_string().contains("PHP library"));

    let _processes = process::fake().with("pdftoppm *", "");
    let vision = pdf().vision_with("magic").await;

    // Rasterizing finds no pages here, so there is nothing to read and nothing to reject: the engine
    // is only asked for when there is a page.
    assert_eq!(vision.expect("no pages"), "");
}

#[laravel::test(app = create)]
async fn the_text_layer_is_read_with_ghostscript_by_default(_app: Application) -> larascraper::Result<()> {
    let processes = process::fake().with("gs *", "  Hola   mundo\n\n\n\nSegunda  línea \n");

    let text = pdf().text().await?;

    assert_eq!(text, "Hola mundo\n\nSegunda línea");

    processes.assert_ran_where(|process: &Invocation| {
        process.program() == "gs"
            && process
                .arguments()
                .iter()
                .any(|argument| argument == "-sDEVICE=txtwrite")
            && process.arguments().iter().any(|argument| argument == "-dSAFER")
            && process
                .arguments()
                .last()
                .is_some_and(|argument| argument.to_string_lossy().ends_with(".pdf"))
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn poppler_reads_the_layout_to_standard_output(_app: Application) -> larascraper::Result<()> {
    let processes = process::fake().with("pdftotext *", "layout text");

    assert_eq!(pdf().text_with("poppler").await?, "layout text");

    processes.assert_ran_where(|process: &Invocation| {
        process.program() == "pdftotext" && process.arguments()[0] == "-layout" && process.arguments()[2] == "-"
    });

    Ok(())
}

#[laravel::test(app = create)]
async fn the_text_is_repaired_when_it_comes_double_encoded(_app: Application) -> larascraper::Result<()> {
    let _processes = process::fake().with("gs *", "nÃºmero de expediente");

    assert_eq!(pdf().text().await?, "número de expediente");

    Ok(())
}

#[laravel::test(app = create)]
async fn a_missing_tool_says_which_package_to_install(_app: Application) {
    let _processes = process::fake().with("gs *", process::result().failed_to_start(std::io::ErrorKind::NotFound));

    let error = pdf().text().await.expect_err("no ghostscript");

    assert_eq!(
        error.to_string(),
        "The [gs] binary is not installed (from ghostscript). Install it to use this engine."
    );
}

/// Fakes `pdftoppm` by writing the page images it would, and `tesseract` by reading the page number
/// from the file name.
fn fake_pages(pages: usize) -> process::ProcessFake {
    process::fake()
        .with("pdftoppm *", move |process: &Invocation| {
            let prefix = process
                .arguments()
                .last()
                .expect("a prefix")
                .to_string_lossy()
                .into_owned();

            for page in 1..=pages {
                std::fs::write(format!("{prefix}-{page}.png"), format!("png {page}")).expect("an image");
            }

            process::result()
        })
        .with("tesseract *", |process: &Invocation| {
            let image = process.arguments()[0].to_string_lossy().into_owned();
            let page = image
                .rsplit('-')
                .next()
                .unwrap_or_default()
                .trim_end_matches(".png")
                .to_owned();

            process::result().output(format!("  texto de la página {page}  "))
        })
}

#[laravel::test(app = create)]
async fn tesseract_reads_every_page_in_order_and_cleans_up(_app: Application) -> larascraper::Result<()> {
    let processes = fake_pages(3);

    let text = pdf().vision_with("tesseract").await?;

    assert_eq!(
        text,
        "texto de la página 1\n\ntexto de la página 2\n\ntexto de la página 3"
    );

    processes.assert_ran_where(|process: &Invocation| {
        process.program() == "pdftoppm"
            && process.arguments().first().is_some_and(|argument| argument == "-r")
            && process.arguments()[1] == "150"
    });
    processes.assert_ran_where(|process: &Invocation| {
        process.program() == "tesseract" && process.arguments().contains(&"spa".into())
    });

    // The images do not outlive the call.
    let prefix = processes
        .ran()
        .iter()
        .find(|process| process.program() == "pdftoppm")
        .and_then(|process| {
            process
                .arguments()
                .last()
                .map(|prefix| prefix.to_string_lossy().into_owned())
        })
        .expect("pdftoppm ran");
    let name = std::path::Path::new(&prefix)
        .file_name()
        .expect("a name")
        .to_string_lossy()
        .into_owned();

    let leftovers = std::fs::read_dir(std::env::temp_dir())
        .expect("a temp dir")
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&name))
        .count();

    assert_eq!(leftovers, 0);

    Ok(())
}

fn tuned() -> Application {
    configure()
        .with_config(|config, _| {
            let config = config.section_mut::<LarascraperConfig>();

            config.vision_dpi = 300;
            config.vision_lang = "eng".to_owned();
            config.openai_key = Some("sk-test".to_owned());
            config.vision_model = "gpt-test".to_owned();
            config.vision_base_url = "https://ai.example.com/v1/".to_owned();
            config.vision_max_tokens = 123;
        })
        .create()
}

#[laravel::test(app = tuned)]
async fn the_dpi_and_the_language_come_from_the_configuration(_app: Application) -> larascraper::Result<()> {
    let processes = fake_pages(1);

    pdf().vision_with("tesseract").await?;

    processes
        .assert_ran_where(|process: &Invocation| process.program() == "pdftoppm" && process.arguments()[1] == "300");
    processes.assert_ran_where(|process: &Invocation| {
        process.program() == "tesseract" && process.arguments().contains(&"eng".into())
    });

    Ok(())
}

#[laravel::test(app = tuned)]
async fn the_vision_model_is_asked_for_every_page(_app: Application) -> larascraper::Result<()> {
    let _processes = fake_pages(2);
    let http = client::fake().with(
        "ai.example.com/*",
        json!({ "choices": [{ "message": { "content": "```\nPágina   leída\n```" } }] }),
    );

    let text = pdf().vision().await?;

    assert_eq!(text, "Página leída\n\nPágina leída");

    http.assert_sent_count(2);
    http.assert_sent(|request| {
        request.url() == "https://ai.example.com/v1/chat/completions"
            && request.header("authorization") == Some("Bearer sk-test")
            && request.data()["model"] == "gpt-test"
            && request.data()["max_completion_tokens"] == 123
            && request.data()["messages"][1]["content"][0]["image_url"]["url"]
                .as_str()
                .is_some_and(|url| url.starts_with("data:image/png;base64,"))
    });

    Ok(())
}

#[laravel::test(app = tuned)]
async fn a_failed_vision_request_reports_the_status_and_the_body(_app: Application) {
    let _processes = fake_pages(1);
    let _http = client::fake().with("*", client::response().status(401).body("bad key"));

    let error = pdf().vision().await.expect_err("unauthorized");

    assert_eq!(error.to_string(), "vision(\"ai\") request failed: HTTP 401 bad key");
}

#[laravel::test(app = create)]
async fn vision_needs_an_api_key(_app: Application) {
    let _processes = fake_pages(1);

    let error = pdf().vision().await.expect_err("no key");

    assert!(error.to_string().contains("needs an OpenAI API key"));
}
