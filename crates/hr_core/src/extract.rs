//! Turns resume files (PDF, Word .docx, plain text) into plain text.

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::LazyLock;

pub const RESUME_EXTENSIONS: &[&str] = &["pdf", "docx", "txt", "md", "rtf"];

pub fn is_resume_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| RESUME_EXTENSIONS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn extract_file(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("could not read {}", path.display()))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    extract_bytes(&bytes, &ext)
}

/// Extract text from file bytes given its extension (without the dot).
pub fn extract_bytes(bytes: &[u8], ext: &str) -> Result<String> {
    let text = match ext {
        "pdf" => extract_pdf(bytes)?,
        "docx" => extract_docx(bytes)?,
        "doc" => bail!("old .doc files are not supported; save it as .docx or PDF"),
        "rtf" => strip_rtf(&String::from_utf8_lossy(bytes)),
        "txt" | "md" | "" => String::from_utf8_lossy(bytes).to_string(),
        other => bail!("unsupported file type .{other}"),
    };
    let text = tidy(&text);
    if text.trim().len() < 20 {
        bail!("no readable text found (it may be a scanned image)");
    }
    Ok(text)
}

fn extract_pdf(bytes: &[u8]) -> Result<String> {
    // pdf-extract can panic on unusual files, so keep that inside this call.
    let owned = bytes.to_vec();
    match std::panic::catch_unwind(move || pdf_extract::extract_text_from_mem(&owned)) {
        Ok(Ok(t)) => Ok(t),
        Ok(Err(e)) => Err(anyhow!("could not read PDF: {e}")),
        Err(_) => Err(anyhow!("could not read PDF (unusual file format)")),
    }
}

static W_PARA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</w:p>|<w:br[^>]*/>|<w:tab/>").unwrap());
static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());

/// The most text a Word file's body may unpack to (real resumes are well under 5 MB).
pub const DOCX_MAX_XML: u64 = 50 * 1024 * 1024;

fn extract_docx(bytes: &[u8]) -> Result<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).context("not a valid .docx file")?;
    // A Word file is a ZIP, so a tiny file can unpack to gigabytes. Read
    // at most DOCX_MAX_XML bytes of the body and refuse anything bigger.
    let mut raw = Vec::new();
    zip.by_name("word/document.xml")
        .context("this .docx has no document body")?
        .take(DOCX_MAX_XML + 1)
        .read_to_end(&mut raw)?;
    if raw.len() as u64 > DOCX_MAX_XML {
        bail!("this .docx is too large to read");
    }
    let xml = String::from_utf8_lossy(&raw).into_owned();
    let with_breaks = W_PARA.replace_all(&xml, |c: &regex::Captures| {
        if c[0].starts_with("<w:tab") { "\t".to_string() } else { "\n".to_string() }
    });
    let plain = TAGS.replace_all(&with_breaks, "");
    Ok(decode_entities(&plain))
}

pub fn decode_entities(s: &str) -> String {
    let mut out = s
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&#x2F;", "/")
        .replace("&#47;", "/")
        .replace("&nbsp;", " ");
    static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#(x?)([0-9a-fA-F]+);").unwrap());
    out = NUM
        .replace_all(&out, |c: &regex::Captures| {
            let radix = if &c[1] == "x" { 16 } else { 10 };
            u32::from_str_radix(&c[2], radix)
                .ok()
                .and_then(char::from_u32)
                .map(|ch| ch.to_string())
                .unwrap_or_default()
        })
        .to_string();
    out.replace("&amp;", "&")
}

fn strip_rtf(s: &str) -> String {
    static CTRL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\\[a-z]+-?\d* ?|[{}]").unwrap());
    let s = s.replace("\\par", "\n");
    CTRL.replace_all(&s, "").to_string()
}

/// Normalise whitespace while keeping line breaks.
pub fn tidy(s: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    for line in s.replace('\r', "\n").lines() {
        let l = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if l.is_empty() && lines.last().map(|x| x.is_empty()).unwrap_or(true) {
            continue;
        }
        lines.push(l);
    }
    lines.join("\n").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn docx(body: &[u8]) -> Vec<u8> {
        let mut buf = Cursor::new(vec![]);
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            w.start_file("word/document.xml", zip::write::SimpleFileOptions::default()).unwrap();
            std::io::Write::write_all(&mut w, body).unwrap();
            w.finish().unwrap();
        }
        buf.into_inner()
    }

    #[test]
    fn reads_a_small_docx() {
        let d = docx(b"<w:p><w:t>Asha Rao, backend engineer</w:t></w:p><w:p><w:t>Rust &amp; Go for five years</w:t></w:p>");
        let t = extract_bytes(&d, "docx").unwrap();
        assert!(t.contains("Asha Rao") && t.contains("Rust & Go"), "{t}");
    }

    #[test]
    fn refuses_a_docx_bomb() {
        // About 51 MB of the same letter squeezes to well under 1 MB.
        let body = vec![b'a'; (DOCX_MAX_XML + 1024 * 1024) as usize];
        let d = docx(&body);
        assert!(d.len() < 1024 * 1024);
        assert!(extract_bytes(&d, "docx").is_err());
    }
}
