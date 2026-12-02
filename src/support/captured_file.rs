use std::path::{Path, PathBuf};
use std::sync::Arc;

use laravel::http::client;
use laravel::process::Process;
use laravel::time::ToSpan;
use serde_json::json;

use crate::config::config;
use crate::error::{Error, Result};

/// A file captured during a scrape, such as a PDF, reachable as `this.request().file`.
///
/// Turn it into text with `text()`, the text layer of the PDF, fast and free, or `vision()`, OCR for
/// scanned pages. Or handle the bytes with `bytes()` and `save()`. Extraction shells out to system
/// tools (ghostscript, poppler, tesseract) and, for `vision("ai")`, to a vision model; each engine
/// fails with a clear message when its tool is missing.
#[derive(Debug, Clone, Default)]
pub struct CapturedFile {
    bytes: Arc<Vec<u8>>,
    content_type: Option<String>,
}

impl CapturedFile {
    /// A file holding `bytes`.
    pub fn new(bytes: impl Into<Vec<u8>>, content_type: Option<String>) -> Self {
        Self {
            bytes: Arc::new(bytes.into()),
            content_type,
        }
    }

    /// The raw bytes of the file.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The content type, such as `application/pdf`.
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// Size in bytes.
    pub fn size(&self) -> usize {
        self.bytes.len()
    }

    /// Write the bytes to disk and return the path.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be written.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        let path = path.as_ref();

        std::fs::write(path, self.bytes.as_slice()).map_err(laravel::Error::from)?;

        Ok(path.to_path_buf())
    }

    /// Extract the text layer of the PDF with ghostscript.
    ///
    /// No OCR: it reads the text the PDF already contains. Returns an empty string for a scanned PDF
    /// that has no text layer, so you can fall back to [`vision`](Self::vision).
    ///
    /// # Errors
    ///
    /// Fails when the engine is not installed.
    pub async fn text(&self) -> Result<String> {
        self.text_with("gs").await
    }

    /// Extract the text layer with an engine of your choice: `gs` (ghostscript) or `poppler`
    /// (`pdftotext`).
    ///
    /// # Errors
    ///
    /// Fails for an unknown engine, or when the engine is not installed.
    pub async fn text_with(&self, engine: &str) -> Result<String> {
        if !matches!(engine, "gs" | "poppler") {
            return Err(Error::logic(if engine == "smalot" {
                "The smalot text engine is a PHP library and has no equivalent here. Use gs or poppler.".to_owned()
            } else {
                format!("Unknown text engine [{engine}]. Use gs or poppler.")
            }));
        }

        if self.bytes.is_empty() {
            return Ok(String::new());
        }

        let pdf = TempPdf::write(&self.bytes)?;

        match engine {
            "gs" => {
                let output = run_tool(
                    &[
                        "gs",
                        "-q",
                        "-dNOPAUSE",
                        "-dBATCH",
                        "-dSAFER",
                        "-sDEVICE=txtwrite",
                        "-sOutputFile=-",
                        &pdf.path_string(),
                    ],
                    "ghostscript",
                )
                .await?;

                Ok(normalize_text(&output))
            }
            _ => {
                let output = run_tool(&["pdftotext", "-layout", &pdf.path_string(), "-"], "poppler-utils").await?;

                Ok(normalize_text(&output))
            }
        }
    }

    /// OCR the PDF with a vision model: rasterize each page to an image and read it. For scanned
    /// PDFs that have no text layer. Slower than [`text`](Self::text), and it costs money.
    ///
    /// # Errors
    ///
    /// Fails when the tools or the API key are missing, or the request fails.
    pub async fn vision(&self) -> Result<String> {
        self.vision_with("ai").await
    }

    /// OCR the PDF with an engine of your choice: `ai` (a vision model) or `tesseract`.
    ///
    /// # Errors
    ///
    /// Fails for an unknown engine, or when its tool or key is missing.
    pub async fn vision_with(&self, engine: &str) -> Result<String> {
        if self.bytes.is_empty() {
            return Ok(String::new());
        }

        let pdf = TempPdf::write(&self.bytes)?;
        let images = rasterize(&pdf).await?;
        let mut pages = Vec::new();

        let outcome: Result<()> = async {
            for image in &images {
                let page = match engine {
                    "ai" => ocr_with_ai(image).await?,
                    "tesseract" => ocr_with_tesseract(image).await?,
                    _ => {
                        return Err(Error::logic(format!(
                            "Unknown vision engine [{engine}]. Use ai or tesseract."
                        )));
                    }
                };

                pages.push(page);
            }

            Ok(())
        }
        .await;

        for image in &images {
            let _ = std::fs::remove_file(image);
        }

        outcome?;

        Ok(pages
            .iter()
            .filter(|page| !page.trim().is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
            .trim()
            .to_owned())
    }
}

/// A PDF written to the temporary directory, removed when dropped.
struct TempPdf(PathBuf);

impl TempPdf {
    fn write(bytes: &[u8]) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("lscr_{}.pdf", laravel::str::random(16)));

        std::fs::write(&path, bytes).map_err(laravel::Error::from)?;

        Ok(Self(path))
    }

    fn path_string(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempPdf {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Run a tool and return what it wrote to stdout. A tool that is not installed fails with a message
/// that says which package to install.
async fn run_tool(command: &[&str], package: &str) -> Result<String> {
    let binary = command[0];

    match Process::new(command.iter().copied()).run().await {
        Ok(result) => Ok(result.output().into_owned()),
        Err(error)
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|io| io.kind() == std::io::ErrorKind::NotFound) =>
        {
            Err(Error::Other(laravel::Error::msg(format!(
                "The [{binary}] binary is not installed (from {package}). Install it to use this engine."
            ))))
        }
        Err(error) => Err(error.into()),
    }
}

/// Rasterize every page of the PDF to a PNG with `pdftoppm`. Returns the sorted image paths, which
/// the caller deletes.
async fn rasterize(pdf: &TempPdf) -> Result<Vec<PathBuf>> {
    let dpi = config().vision_dpi;
    let prefix_name = format!("lscrimg_{}", laravel::str::random(16));
    let directory = std::env::temp_dir();
    let prefix = directory.join(&prefix_name);

    run_tool(
        &[
            "pdftoppm",
            "-r",
            &dpi.to_string(),
            "-png",
            &pdf.path_string(),
            &prefix.to_string_lossy(),
        ],
        "poppler-utils",
    )
    .await?;

    let mut images: Vec<PathBuf> = std::fs::read_dir(&directory)
        .map_err(laravel::Error::from)?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(&prefix_name) && name.ends_with(".png"))
        })
        .collect();

    images.sort();

    Ok(images)
}

async fn ocr_with_tesseract(image: &Path) -> Result<String> {
    let language = config().vision_lang;
    let output = run_tool(
        &["tesseract", &image.to_string_lossy(), "stdout", "-l", &language],
        "tesseract-ocr (with language data)",
    )
    .await?;

    Ok(normalize_text(&output))
}

/// OCR one page image with a vision model: an OpenAI compatible chat completion with an image.
async fn ocr_with_ai(image: &Path) -> Result<String> {
    use base64::Engine as _;

    let settings = config();

    let Some(key) = settings.openai_key.filter(|key| !key.is_empty()) else {
        return Err(Error::Other(laravel::Error::msg(
            "vision(\"ai\") needs an OpenAI API key. Set the openai_key configuration or OPENAI_API_KEY.",
        )));
    };

    let encoded = base64::engine::general_purpose::STANDARD.encode(std::fs::read(image).map_err(laravel::Error::from)?);

    let response = client::post(format!(
        "{}/chat/completions",
        settings.vision_base_url.trim_end_matches('/')
    ))
    .token(&key)
    .timeout(120.seconds())
    .json(json!({
        "model": settings.vision_model,
        "messages": [
            {
                "role": "system",
                "content": "Extract the literal text from this image, preserving the structure, order and hierarchy (headings, subheadings, lists). Do NOT translate, comment or interpret. Do NOT wrap the output in markdown code fences or backticks. Output only the text present in the image. If the image has no readable text, return an empty string.",
            },
            {
                "role": "user",
                "content": [
                    { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{encoded}") } },
                ],
            },
        ],
        "max_completion_tokens": settings.vision_max_tokens,
    }))
    .await
    .map_err(laravel::Error::from)?;

    if response.failed() {
        return Err(Error::Other(laravel::Error::msg(format!(
            "vision(\"ai\") request failed: HTTP {} {}",
            response.status().as_u16(),
            response.text()
        ))));
    }

    let body: serde_json::Value = response.json().map_err(laravel::Error::from)?;
    let content = body["choices"][0]["message"]["content"].as_str().unwrap_or_default();

    Ok(normalize_text(&strip_code_fences(content)))
}

/// Drop markdown code fence lines, which vision models sometimes wrap a page in despite the
/// instruction not to. Fence-only lines are removed; the content between them is kept.
pub(crate) fn strip_code_fences(text: &str) -> String {
    text.lines()
        .filter(|line| {
            let line = line.trim();
            let ticks = line.chars().take_while(|character| *character == '`').count();

            !(ticks >= 3 && line[ticks..].chars().all(|character| character.is_ascii_alphanumeric()))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Collapse whitespace and repair the classic double encoded UTF-8 mojibake (`nÃºmero` for
/// `número`).
pub(crate) fn normalize_text(text: &str) -> String {
    let text = fix_mojibake(text);

    let mut collapsed = String::with_capacity(text.len());
    let mut blanks = false;

    for character in text.chars() {
        if character == ' ' || character == '\t' {
            if !blanks {
                collapsed.push(' ');
            }

            blanks = true;
        } else {
            blanks = false;
            collapsed.push(character);
        }
    }

    let mut result = String::with_capacity(collapsed.len());
    let mut newlines = 0;

    for character in collapsed.chars() {
        if character == '\n' {
            newlines += 1;

            if newlines > 2 {
                continue;
            }
        } else {
            newlines = 0;
        }

        result.push(character);
    }

    result.trim().to_owned()
}

const MOJIBAKE_MARKERS: [&str; 14] = [
    "Ã¡", "Ã©", "Ã\u{AD}", "Ã³", "Ãº", "Ã±", "Ã‘", "Â¡", "Â¿", "Â°", "Ã¼", "Ãœ", "Ã§", "Ã‡",
];

pub(crate) fn fix_mojibake(text: &str) -> String {
    if !MOJIBAKE_MARKERS.iter().any(|marker| text.contains(marker)) {
        return text.to_owned();
    }

    let bytes: Vec<u8> = text
        .chars()
        .map(|character| u8::try_from(u32::from(character)).unwrap_or(b'?'))
        .collect();

    let fixed = String::from_utf8_lossy(&bytes).into_owned();

    if fixed.is_empty() {
        return text.to_owned();
    }

    let count = |value: &str| -> usize {
        MOJIBAKE_MARKERS
            .iter()
            .map(|marker| value.matches(marker).count())
            .sum()
    };

    if count(&fixed) < count(text) {
        fixed
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::{fix_mojibake, normalize_text, strip_code_fences};

    #[test]
    fn strip_code_fences_removes_fence_only_lines() {
        let wrapped = "```text\nTitle\n\n- one\n- two\n```";

        assert_eq!(strip_code_fences(wrapped), "Title\n\n- one\n- two");
        assert_eq!(strip_code_fences("  ```  \nbody\n````md\n"), "body");
        // A fence inside a line of text is text.
        assert_eq!(strip_code_fences("use ``` to fence"), "use ``` to fence");
        // Only fences with a language made of letters and digits are fences.
        assert_eq!(strip_code_fences("```a b\nx"), "```a b\nx");
    }

    #[test]
    fn fix_mojibake_repairs_double_encoded_utf8() {
        assert_eq!(fix_mojibake("nÃºmero 5 aÃ±o ni\u{c3}\u{b1}o"), "número 5 año niño");
        assert_eq!(fix_mojibake("¿Qué tal?"), "¿Qué tal?");
        assert_eq!(fix_mojibake("plain ascii"), "plain ascii");
    }

    #[test]
    fn normalize_text_collapses_whitespace_and_blank_lines() {
        assert_eq!(normalize_text("  a \t\t b  \n\n\n\n c  "), "a b \n\n c");
        assert_eq!(normalize_text("\n\none\n\n\n\ntwo\n"), "one\n\ntwo");
        assert_eq!(normalize_text(""), "");
    }
}
