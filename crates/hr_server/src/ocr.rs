//! Reading scanned resumes: photos of a resume, and PDFs that are only
//! pictures of pages, through Tesseract text recognition (server setting
//! `ocr`, with `tesseract` and, for PDFs, `pdftoppm` from Poppler).
//!
//! Like ffmpeg for recordings, both programs run with no environment, a
//! memory and CPU limit, a time limit, and in a folder of their own that is
//! removed afterwards, because they read files from strangers.

use crate::media::{find_program, limited, run};
use crate::state::AppState;
use anyhow::{bail, Context, Result};
use std::time::Duration;

pub const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "tif", "tiff"];
const MAX_PAGES: u32 = 5;

pub fn is_image(ext: &str) -> bool { IMAGE_EXTENSIONS.contains(&ext) }

/// The picture type from the file's own bytes, so a renamed file can't
/// reach the reader as something else.
pub fn image_kind(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) { Some("png") }
    else if b.starts_with(&[0xFF, 0xD8, 0xFF]) { Some("jpg") }
    else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" { Some("webp") }
    else if b.starts_with(b"II*\0") || b.starts_with(b"MM\0*") { Some("tif") }
    else { None }
}

/// Whether text taken out of a PDF is too thin to be the resume itself,
/// so the pages are probably pictures.
pub fn looks_scanned(text: &str) -> bool {
    text.chars().filter(|c| c.is_alphanumeric()).count() < 60
}

fn languages(s: &str) -> String {
    let l: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '+' || *c == '_').take(60).collect();
    if l.is_empty() { "eng".into() } else { l }
}

pub async fn read(st: &AppState, ext: &str, bytes: &[u8]) -> Result<String> {
    if !st.settings.ocr { bail!("this is a scanned resume, and text recognition isn't turned on for this server"); }
    let tess = find_program(&st.settings.tesseract).context("text recognition (tesseract) isn't installed on this server")?;
    let dir = st.settings.data_dir.join("tmp").join(format!("ocr-{}", uuid::Uuid::new_v4()));
    tokio::fs::create_dir_all(&dir).await?;
    let out = async {
        let mut pages = vec![];
        if ext == "pdf" {
            let pdftoppm = find_program(&st.settings.pdftoppm).context("pdftoppm (Poppler) isn't installed on this server")?;
            let input = dir.join("in.pdf");
            tokio::fs::write(&input, bytes).await?;
            let mut cmd = limited(&pdftoppm, 512, 60);
            // -scale-to keeps a page with a huge stated size from becoming a huge picture.
            cmd.current_dir(&dir).args(["-r", "200", "-scale-to", "2400", "-gray", "-png", "-f", "1", "-l", &MAX_PAGES.to_string()]).arg(&input).arg(dir.join("page"));
            run(cmd, Duration::from_secs(90), "the PDF page reader").await?;
            let mut rd = tokio::fs::read_dir(&dir).await?;
            while let Some(e) = rd.next_entry().await? {
                let n = e.file_name().to_string_lossy().to_string();
                if n.starts_with("page") && n.ends_with(".png") { pages.push(e.path()); }
            }
            pages.sort();
        } else {
            let kind = image_kind(bytes).context("that picture isn't a PNG, JPEG, WebP or TIFF")?;
            let p = dir.join(format!("in.{kind}"));
            tokio::fs::write(&p, bytes).await?;
            pages.push(p);
        }
        if pages.is_empty() { bail!("the PDF has no pages to read"); }
        let mut text = String::new();
        for p in pages.iter().take(MAX_PAGES as usize) {
            let mut cmd = limited(&tess, st.settings.ocr_memory_mb.max(256), 60);
            cmd.env("OMP_THREAD_LIMIT", "1").current_dir(&dir).arg(p).arg("stdout").args(["-l", &languages(&st.settings.ocr_languages), "--psm", "3"]);
            let out = run(cmd, Duration::from_secs(90), "text recognition").await?;
            text.push_str(&String::from_utf8_lossy(&out));
            text.push('\n');
            if text.len() > 200_000 { break; }
        }
        Ok::<_, anyhow::Error>(text)
    }.await;
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let text = out?;
    if text.trim().is_empty() { bail!("no text could be read from the scan; try a clearer picture"); }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_are_known_by_their_bytes() {
        assert_eq!(image_kind(b"\x89PNG\r\n\x1a\n"), Some("png"));
        assert_eq!(image_kind(b"%PDF-1.4"), None);
        assert!(looks_scanned("  \n 1 2 "));
        assert!(!looks_scanned(&"Experienced Rust engineer ".repeat(5)));
        assert_eq!(languages("eng+hin; rm -rf /"), "eng+hinrmrf");
    }
}
