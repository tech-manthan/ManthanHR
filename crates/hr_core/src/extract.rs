//! Turns resume files (PDF, Word .docx, plain text) into plain text.

use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::LazyLock;

/// Files taken as resumes. Pictures (photos or scans) are read by the
/// server's text recognition, when it has it.
pub const RESUME_EXTENSIONS: &[&str] = &["pdf", "docx", "txt", "md", "rtf", "png", "jpg", "jpeg", "webp", "tif", "tiff"];

/// A resume that is a document, not a picture. Mail intake takes only
/// these, since pictures in mail are mostly logos and signatures.
pub fn is_document_resume(path: &Path) -> bool {
    is_resume_file(path) && path.extension().and_then(|e| e.to_str())
        .map(|e| matches!(e.to_lowercase().as_str(), "pdf" | "docx" | "txt" | "md" | "rtf")).unwrap_or(false)
}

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

/// Most a PDF's compressed parts may unpack to, all together. A resume's
/// text and fonts are a few megabytes; a "PDF bomb" of 1 MB can unpack to
/// many gigabytes and take the server down.
pub const PDF_MAX_UNPACKED: u64 = 64 * 1024 * 1024;

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() { return None; }
    hay[from..].windows(needle.len()).position(|w| w == needle).map(|p| p + from)
}

/// Unpack one compressed part, counting every byte against the budget. A
/// part that unpacks to another compressed part is unpacked again, so
/// layered bombs count too.
fn count_unpacked(data: &[u8], used: &mut u64, depth: u8) -> Result<()> {
    let mut d = flate2::read::ZlibDecoder::new(data);
    let mut keep = Vec::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = match d.read(&mut buf) { Ok(0) => break, Ok(n) => n, Err(_) => break };
        *used += n as u64;
        if *used > PDF_MAX_UNPACKED {
            bail!("this PDF unpacks to more than {} MB, which is far more than a resume needs", PDF_MAX_UNPACKED / 1024 / 1024);
        }
        if depth < 3 && keep.len() < PDF_MAX_UNPACKED as usize { keep.extend_from_slice(&buf[..n]); }
    }
    if depth < 3 && keep.len() > 2 && keep[0] == 0x78 {
        count_unpacked(&keep, used, depth + 1)?;
    }
    Ok(())
}

/// Checks a PDF before the real reader sees it: refuses the compression
/// kinds resumes don't use and that can't be measured cheaply, and refuses
/// files whose compressed parts unpack to more than [`PDF_MAX_UNPACKED`].
pub fn check_pdf_size(bytes: &[u8]) -> Result<()> {
    for f in [&b"/LZWDecode"[..], b"/RunLengthDecode"] {
        if find(bytes, f, 0).is_some() {
            bail!("this PDF uses an old kind of compression; save it again as a normal PDF");
        }
    }
    let mut used = 0u64;
    let mut at = 0;
    while let Some(p) = find(bytes, b"stream", at) {
        at = p + 6;
        if p >= 3 && &bytes[p - 3..p] == b"end" { continue; }
        let mut start = at;
        if bytes.get(start) == Some(&b'\r') { start += 1; }
        if bytes.get(start) == Some(&b'\n') { start += 1; }
        let end = find(bytes, b"endstream", start).unwrap_or(bytes.len());
        count_unpacked(&bytes[start..end], &mut used, 0)?;
        at = end;
    }
    Ok(())
}

fn extract_pdf(bytes: &[u8]) -> Result<String> {
    check_pdf_size(bytes)?;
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
mod pdf_bomb_tests {
    use super::*;
    use std::io::Write;

    fn zlib(data: &[u8]) -> Vec<u8> {
        let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        e.write_all(data).unwrap();
        e.finish().unwrap()
    }

    fn pdf_with_stream(stream: &[u8]) -> Vec<u8> {
        let mut v = b"%PDF-1.4\n1 0 obj\n<< /Length 9 /Filter /FlateDecode >>\nstream\n".to_vec();
        v.extend_from_slice(stream);
        v.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
        v
    }

    #[test]
    fn a_pdf_bomb_is_refused_before_reading() {
        let bomb = zlib(&vec![b'A'; 80 * 1024 * 1024]);
        assert!(bomb.len() < 200 * 1024, "the bomb is small: {}", bomb.len());
        let err = check_pdf_size(&pdf_with_stream(&bomb)).unwrap_err().to_string();
        assert!(err.contains("unpacks to more than"), "{err}");
        // Layered: a small part that unpacks to another compressed part.
        let layered = zlib(&zlib(&vec![0u8; 200 * 1024 * 1024]));
        assert!(check_pdf_size(&pdf_with_stream(&layered)).is_err());
        assert!(extract_bytes(&pdf_with_stream(&bomb), "pdf").is_err());
    }

    #[test]
    fn normal_pdf_parts_pass_and_old_compression_is_refused() {
        assert!(check_pdf_size(&pdf_with_stream(&zlib(b"BT (Ravi Kumar) Tj ET"))).is_ok());
        assert!(check_pdf_size(b"%PDF-1.4 << /Filter /LZWDecode >> stream\nxx\nendstream").is_err());
    }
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
