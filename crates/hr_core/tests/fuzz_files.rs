//! Booby-trapped and broken files: thousands of mangled PDFs, Word files and
//! RTF documents must each give text or a clean error, quickly, never crash.
//! `FUZZ_ROUNDS=20000 cargo test -p hr_core --test fuzz_files --release` runs longer.

use hr_core::extract::extract_bytes;
use std::io::Write;
use std::time::{Duration, Instant};

fn pdf() -> Vec<u8> {
    let body = "BT /F1 12 Tf 72 720 Td (Ravi Kumar ravi@example.com Rust PostgreSQL Docker engineer) Tj ET";
    let objs = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_string(),
        format!("<< /Length {} >>\nstream\n{body}\nendstream", body.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = vec![];
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs { out.extend(format!("{o:010} 00000 n \n").as_bytes()); }
    out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn docx() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o: zip::write::SimpleFileOptions = Default::default();
        z.start_file("[Content_Types].xml", o).unwrap();
        z.write_all(br#"<?xml version="1.0"?><Types/>"#).unwrap();
        z.start_file("word/document.xml", o).unwrap();
        z.write_all(br#"<w:document xmlns:w="w"><w:body><w:p><w:r><w:t>Ravi Kumar ravi@example.com Rust PostgreSQL Docker engineer</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
        z.finish().unwrap();
    }
    buf.into_inner()
}

fn rtf() -> Vec<u8> {
    br"{\rtf1\ansi{\fonttbl\f0 Arial;}\f0 Ravi Kumar \par ravi@example.com \par Rust PostgreSQL Docker engineer}".to_vec()
}

/// A small, fast random number source, so failures can be replayed by seed.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; self.0 }
    fn below(&mut self, n: usize) -> usize { (self.next() % n.max(1) as u64) as usize }
}

fn mangle(seed: &[u8], r: &mut Rng) -> Vec<u8> {
    let mut v = seed.to_vec();
    for _ in 0..=r.below(8) {
        match r.below(6) {
            0 if !v.is_empty() => { let i = r.below(v.len()); v[i] = r.next() as u8; }
            1 => { let i = r.below(v.len() + 1); v.truncate(i); }
            2 => { let i = r.below(v.len() + 1); let junk: Vec<u8> = (0..r.below(64)).map(|_| r.next() as u8).collect(); v.splice(i..i, junk); }
            3 => { // numbers that blow up counts and lengths
                let i = r.below(v.len() + 1);
                let n = ["999999999", "-1", "4294967296", "0", "1e308", "18446744073709551615"][r.below(6)];
                v.splice(i..i, n.bytes());
            }
            4 if v.len() > 4 => { let a = r.below(v.len()); let b = r.below(v.len()); let (a, b) = (a.min(b), a.max(b)); let part = v[a..b].to_vec(); v.splice(b..b, part); }
            _ => { // deep nesting
                let i = r.below(v.len() + 1);
                let open = ["[", "<<", "{", "("][r.below(4)].repeat(r.below(5000));
                v.splice(i..i, open.bytes());
            }
        }
    }
    v
}

#[test]
fn mangled_files_never_crash_or_hang() {
    let rounds: usize = std::env::var("FUZZ_ROUNDS").ok().and_then(|s| s.parse().ok()).unwrap_or(600);
    let seeds = [("pdf", pdf()), ("docx", docx()), ("rtf", rtf())];
    for (ext, s) in &seeds {
        assert!(extract_bytes(s, ext).unwrap().contains("Ravi Kumar"), "seed {ext} should read");
    }
    let mut r = Rng(0x5eed_1234_abcd_ef01);
    let mut slowest = (Duration::ZERO, String::new());
    for i in 0..rounds {
        let (ext, seed) = &seeds[i % seeds.len()];
        let input = mangle(seed, &mut r);
        let t = Instant::now();
        let outcome = std::panic::catch_unwind(|| extract_bytes(&input, ext));
        let took = t.elapsed();
        assert!(outcome.is_ok(), "round {i} ({ext}) crashed");
        if took > slowest.0 { slowest = (took, format!("round {i} ({ext}, {} bytes)", input.len())); }
    }
    assert!(slowest.0 < Duration::from_secs(5), "slowest file took {:?}: {}", slowest.0, slowest.1);
    eprintln!("slowest: {:?} at {}", slowest.0, slowest.1);
}

/// Reads one file given in FUZZ_FILE, to measure a single hostile file by hand.
#[test]
#[ignore]
fn read_one_file() {
    let p = std::env::var("FUZZ_FILE").unwrap();
    let ext = p.rsplit('.').next().unwrap().to_string();
    let t = Instant::now();
    let r = extract_bytes(&std::fs::read(&p).unwrap(), &ext);
    eprintln!("{:?} in {:?}", r.map(|s| s.len()), t.elapsed());
}
