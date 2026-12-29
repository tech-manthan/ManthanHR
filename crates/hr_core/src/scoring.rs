//! JD relevance scoring that runs on the HR's own computer, with no paid AI.
//!
//! Score out of 100:
//! - required skills covered: 50
//! - nice-to-have skills covered: 10
//! - wording overlap with the JD (keyword similarity): 20
//! - experience against the JD's minimum years: 15
//! - location match (or the job is remote): 5
//!
//! When Ollama is switched on, a local embedding similarity is blended in
//! (see `blend_semantic`).

use crate::models::{Candidate, Job, ScoreResult};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

const STOPWORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "of", "to", "in", "for", "on", "with", "at", "by", "from", "as",
    "is", "are", "was", "were", "be", "been", "will", "would", "can", "could", "should", "this",
    "that", "these", "those", "it", "its", "we", "our", "you", "your", "they", "their", "he", "she",
    "his", "her", "i", "my", "me", "us", "have", "has", "had", "do", "does", "did", "not", "but",
    "if", "so", "than", "then", "also", "such", "into", "over", "about", "who", "what", "which",
    "all", "any", "each", "more", "most", "other", "some", "very", "years", "year", "experience",
    "work", "working", "job", "role", "team", "company", "candidate", "ability", "strong", "good",
    "etc", "using", "used", "use", "including", "within", "across", "per", "new", "must", "required",
    "preferred", "plus", "responsibilities", "requirements", "skills", "knowledge", "looking",
];

static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-z][a-z0-9+#.]{1,}").unwrap());

fn stem(w: &str) -> String {
    let w = w.trim_end_matches('.');
    for suf in ["ing", "ed", "es", "s"] {
        if w.len() > suf.len() + 3 && w.ends_with(suf) {
            return w[..w.len() - suf.len()].to_string();
        }
    }
    w.to_string()
}

pub fn term_freq(text: &str) -> HashMap<String, f64> {
    let lower = text.to_lowercase();
    let stop: HashSet<&str> = STOPWORDS.iter().copied().collect();
    let mut tf = HashMap::new();
    for m in WORD.find_iter(&lower) {
        let w = m.as_str().trim_end_matches('.');
        if stop.contains(w) || w.len() < 2 {
            continue;
        }
        *tf.entry(stem(w)).or_insert(0.0) += 1.0;
    }
    tf
}

pub fn cosine(a: &HashMap<String, f64>, b: &HashMap<String, f64>) -> f64 {
    let dot: f64 = a.iter().filter_map(|(k, v)| b.get(k).map(|w| v * w)).sum();
    let na: f64 = a.values().map(|v| v * v).sum::<f64>().sqrt();
    let nb: f64 = b.values().map(|v| v * v).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 { 0.0 } else { dot / (na * nb) }
}

/// Words that suggest a person's gender, age or family status. Blind screening
/// removes them before scoring and from what HR sees.
const BLIND_WORDS: &[&str] = &[
    "he", "she", "him", "her", "his", "hers", "mr", "mrs", "ms", "miss", "male", "female", "man",
    "woman", "married", "unmarried", "single", "divorced", "husband", "wife", "father", "mother",
    "son of", "daughter of", "s/o", "d/o", "w/o", "gender", "sex", "marital status", "religion",
    "caste", "nationality", "date of birth", "dob", "age",
];

/// Hide name, contact details, links and personal words from resume text.
pub fn redact_for_blind(text: &str, name: &str) -> String {
    let mut out = text.to_string();
    for part in name.split_whitespace().filter(|p| p.len() > 1) {
        let re = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(part))).unwrap();
        out = re.replace_all(&out, "[name]").to_string();
    }
    static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}").unwrap());
    static PHONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:\+\d{1,3}[\s.-]?)?\(?\d[\d\s().-]{8,14}\d").unwrap());
    static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(?:https?://|www\.)\S+|\b(?:linkedin|github)\.com/\S+").unwrap());
    static DOB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(date of birth|dob|age)\s*[:\-]?\s*[\w /.,-]{0,20}").unwrap());
    out = EMAIL.replace_all(&out, "[email]").to_string();
    out = LINK.replace_all(&out, "[link]").to_string();
    out = PHONE.replace_all(&out, "[phone]").to_string();
    out = DOB.replace_all(&out, "[personal detail]").to_string();
    for w in BLIND_WORDS {
        let re = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(w))).unwrap();
        out = re.replace_all(&out, "[hidden]").to_string();
    }
    out
}

fn words(t: &str) -> Vec<String> {
    t.split(|ch: char| !ch.is_alphanumeric() && ch != '+' && ch != '#').filter(|w| !w.is_empty()).map(|w| w.to_lowercase()).collect()
}

/// Signs that a resume was written to game the ranking rather than describe
/// the person: whole runs of the job description pasted in (often as white,
/// invisible text), or one skill repeated over and over.
pub fn gaming_signs(job_description: &str, resume: &str, skills: &[String]) -> Vec<String> {
    let mut out = vec![];
    let jd = words(job_description);
    let rw = words(resume);
    const RUN: usize = 10;
    if jd.len() >= RUN && rw.len() >= RUN {
        let jd_runs: HashSet<&[String]> = jd.windows(RUN).collect();
        let copied = rw.windows(RUN).filter(|w| jd_runs.contains(w)).count();
        if copied >= 3 {
            out.push("Check by eye: the resume repeats the job description word for word".to_string());
        }
    }
    for sk in skills {
        let k = sk.to_lowercase();
        let n = rw.iter().filter(|w| **w == k).count();
        if n >= 15 && n * 20 > rw.len() {
            out.push(format!("Check by eye: \"{sk}\" appears {n} times"));
            break;
        }
    }
    out
}

/// Skills close enough that having one is partial proof of the other. Used
/// for half credit on a required skill the person doesn't list by name.
pub const RELATED: &[(&str, &[&str])] = &[
    ("postgresql", &["mysql", "sql server", "oracle", "sqlite", "sql"]),
    ("mysql", &["postgresql", "sql server", "oracle", "sql"]),
    ("sql server", &["postgresql", "mysql", "oracle", "sql"]),
    ("oracle", &["postgresql", "mysql", "sql server", "sql"]),
    ("mongodb", &["dynamodb", "cassandra"]),
    ("dynamodb", &["mongodb", "cassandra"]),
    ("redis", &["elasticsearch"]),
    ("react", &["next.js", "react native", "vue", "angular", "svelte"]),
    ("next.js", &["react"]),
    ("vue", &["react", "angular", "svelte"]),
    ("angular", &["react", "vue"]),
    ("svelte", &["react", "vue"]),
    ("react native", &["react", "flutter"]),
    ("flutter", &["react native", "dart"]),
    ("javascript", &["typescript"]),
    ("typescript", &["javascript"]),
    ("node.js", &["express", "javascript"]),
    ("express", &["node.js"]),
    ("django", &["flask", "fastapi"]),
    ("flask", &["django", "fastapi"]),
    ("fastapi", &["flask", "django"]),
    ("spring boot", &["java"]),
    ("java", &["kotlin", "scala"]),
    ("kotlin", &["java"]),
    ("c#", &[".net"]),
    (".net", &["c#"]),
    ("go", &["rust", "c++"]),
    ("rust", &["c++", "go"]),
    ("c++", &["c", "rust"]),
    ("aws", &["gcp", "azure"]),
    ("gcp", &["aws", "azure"]),
    ("azure", &["aws", "gcp"]),
    ("kubernetes", &["docker"]),
    ("docker", &["kubernetes"]),
    ("terraform", &["ansible"]),
    ("ansible", &["terraform"]),
    ("jenkins", &["ci/cd"]),
    ("ci/cd", &["jenkins"]),
    ("kafka", &["spark"]),
    ("spark", &["hadoop", "kafka"]),
    ("hadoop", &["spark"]),
    ("bigquery", &["snowflake"]),
    ("snowflake", &["bigquery"]),
    ("tensorflow", &["pytorch"]),
    ("pytorch", &["tensorflow"]),
    ("power bi", &["tableau", "looker"]),
    ("tableau", &["power bi", "looker"]),
    ("looker", &["tableau", "power bi"]),
    ("selenium", &["cypress", "automation testing"]),
    ("cypress", &["selenium"]),
    ("jest", &["junit"]),
    ("android", &["kotlin", "flutter", "react native"]),
    ("ios", &["swift", "flutter", "react native"]),
    ("tally", &["quickbooks", "zoho"]),
    ("quickbooks", &["tally", "zoho"]),
    ("salesforce", &["hubspot", "crm"]),
    ("hubspot", &["salesforce", "crm"]),
    ("photoshop", &["illustrator", "canva"]),
    ("illustrator", &["photoshop"]),
    ("premiere pro", &["after effects"]),
];

/// The skill the person has that stands in for a missing one, if any.
pub fn related_present<'a>(missing: &str, have: &'a HashSet<String>) -> Option<&'a String> {
    let close = RELATED.iter().find(|(k, _)| *k == missing)?.1;
    close.iter().find_map(|c| have.get(*c))
}

pub fn score(job: &Job, c: &Candidate) -> ScoreResult {
    let skills: HashSet<String> = c.skills.iter().map(|s| s.to_lowercase()).collect();
    let mut reasons = vec![];

    let matched_required: Vec<String> = job.required_skills.iter().filter(|s| skills.contains(*s)).cloned().collect();
    let missing_required: Vec<String> = job.required_skills.iter().filter(|s| !skills.contains(*s)).cloned().collect();
    let matched_nice: Vec<String> = job.nice_skills.iter().filter(|s| skills.contains(*s)).cloned().collect();

    // Weights move to keyword overlap when the JD lists no skills we recognise.
    let (w_req, w_nice, w_kw) = match (job.required_skills.is_empty(), job.nice_skills.is_empty()) {
        (true, true) => (0.0, 0.0, 80.0),
        (true, false) => (0.0, 40.0, 40.0),
        (false, true) => (55.0, 0.0, 25.0),
        (false, false) => (50.0, 10.0, 20.0),
    };

    // A close skill (MySQL for PostgreSQL) earns half the credit.
    let stand_ins: Vec<(String, String)> = missing_required.iter()
        .filter_map(|m| related_present(m, &skills).map(|h| (m.clone(), h.clone()))).collect();
    let req_part = if job.required_skills.is_empty() { 0.0 } else {
        (matched_required.len() as f64 + 0.5 * stand_ins.len() as f64) / job.required_skills.len() as f64 * w_req
    };
    if !job.required_skills.is_empty() {
        reasons.push(format!(
            "Has {} of {} required skills{}",
            matched_required.len(),
            job.required_skills.len(),
            if matched_required.is_empty() { String::new() } else { format!(": {}", matched_required.join(", ")) }
        ));
        if !missing_required.is_empty() {
            reasons.push(format!("Missing: {}", missing_required.join(", ")));
        }
        for (want, has) in &stand_ins {
            reasons.push(format!("Close match: knows {has}, which is near {want} (half credit)"));
        }
    }
    let nice_part = if job.nice_skills.is_empty() { 0.0 } else {
        matched_nice.len() as f64 / job.nice_skills.len() as f64 * w_nice
    };
    if !matched_nice.is_empty() {
        reasons.push(format!("Nice-to-have: {}", matched_nice.join(", ")));
    }

    // Keyword similarity. A cosine of about 0.35 between a JD and a resume is
    // already a strong overlap, so scale it up and cap at 1.
    let blind_text = redact_for_blind(&c.resume_text, &c.name);
    let sim = cosine(&term_freq(&job.description), &term_freq(&format!("{} {}", blind_text, c.skills.join(" "))));
    let mut kw_ratio = (sim / 0.35).min(1.0);
    let gaming = gaming_signs(&job.description, &c.resume_text, &c.skills);
    if !gaming.is_empty() {
        // Copying the JD earns no extra wording credit.
        kw_ratio = kw_ratio.min(0.3);
    }
    let kw_part = kw_ratio * w_kw;
    reasons.push(format!("Wording overlap with the JD: {}%", (kw_ratio * 100.0).round()));
    reasons.extend(gaming);

    let exp_part = match (job.min_years, c.years_experience) {
        (None, _) => 15.0 * 0.8,
        (Some(min), Some(y)) if y >= min => {
            reasons.push(format!("{y} years of experience (JD asks {min}+)"));
            15.0
        }
        (Some(min), Some(y)) => {
            reasons.push(format!("{y} years of experience, below the {min}+ asked"));
            15.0 * (y / min).clamp(0.0, 1.0)
        }
        (Some(_), None) => {
            reasons.push("Years of experience not found in the resume".into());
            15.0 * 0.4
        }
    };

    let loc_part = if job.remote {
        5.0
    } else {
        match (&job.location, &c.location) {
            (Some(j), Some(l)) if j.eq_ignore_ascii_case(l) => {
                reasons.push(format!("Based in {l}"));
                5.0
            }
            (Some(_), Some(l)) => {
                reasons.push(format!("Based in {l}, not the job's city"));
                1.0
            }
            (Some(_), None) => 2.0,
            (None, _) => 5.0,
        }
    };

    let total = (req_part + nice_part + kw_part + exp_part + loc_part).clamp(0.0, 100.0);
    ScoreResult {
        score: (total * 10.0).round() / 10.0,
        matched_required,
        missing_required,
        matched_nice,
        reasons,
    }
}

/// Blend a local-model similarity (0 to 1) into the rule-based score.
pub fn blend_semantic(r: &mut ScoreResult, semantic: f64) {
    blend_semantic_weighted(r, semantic, 0.3, "Local AI meaning match");
}

/// How closely two embeddings point the same way (cosine), turned into a
/// 0 to 100 match. Embeddings of unrelated texts rarely go below 0.3, so the
/// scale starts there.
pub fn semantic_percent(cosine: f64) -> f64 {
    (((cosine.clamp(0.0, 1.0) - 0.3).max(0.0) / 0.6).min(1.0) * 100.0).round()
}

/// Blend a meaning match into the rule score with `weight` (0 to 0.5).
pub fn blend_semantic_weighted(r: &mut ScoreResult, cosine: f64, weight: f64, label: &str) {
    let w = weight.clamp(0.0, 0.5);
    let sem = semantic_percent(cosine);
    r.score = ((r.score * (1.0 - w) + sem * w) * 10.0).round() / 10.0;
    r.reasons.push(format!("{label}: {sem}%"));
}

#[cfg(test)]
mod gaming_tests {
    use super::*;
    #[test]
    fn a_pasted_job_description_is_flagged_and_not_rewarded() {
        let jd = "We are hiring a backend engineer to build payment APIs in Rust and PostgreSQL for millions of merchants across India. You will design services, own reliability, review code and mentor two junior engineers in a small team.";
        let honest = "Ravi Kumar. Backend engineer, 5 years. Built order and billing services in Rust with PostgreSQL at a retail startup; on call for reliability; reviewed code for a team of six.";
        let gamed = format!("Ravi Kumar. Student. {jd}");
        assert!(gaming_signs(jd, honest, &[]).is_empty());
        assert!(!gaming_signs(jd, &gamed, &[]).is_empty());
        let stuffed = format!("Ravi Kumar {}", "rust ".repeat(40));
        assert!(!gaming_signs(jd, &stuffed, &["rust".into()]).is_empty());
        assert!(gaming_signs(jd, "rust rust and more", &["rust".into()]).is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{parse_jd, parse_resume};

    fn cand(text: &str) -> Candidate {
        let i = parse_resume(text, "test", "x.txt", &[]);
        Candidate { name: i.name, skills: i.skills, resume_text: i.resume_text, years_experience: i.years_experience, location: i.location, ..Default::default() }
    }

    #[test]
    fn better_fit_scores_higher() {
        let jd = parse_jd("Rust dev", "Requirements:\n- 3+ years Rust\n- PostgreSQL, Docker\nNice to have: Kubernetes\nLocation: Pune", &[]);
        let good = cand("Asha Rao\nPune\n5 years of experience building Rust services with PostgreSQL, Docker and Kubernetes.");
        let weak = cand("Vikram Shah\nDelhi\n2 years of experience in Excel and sales.");
        let g = score(&jd, &good);
        let w = score(&jd, &weak);
        assert!(g.score > 80.0, "good {}", g.score);
        assert!(w.score < 30.0, "weak {}", w.score);
        assert!(g.missing_required.is_empty());
        assert_eq!(w.missing_required.len(), 3);
    }

    #[test]
    fn a_close_skill_earns_half_credit() {
        let jd = parse_jd("Backend", "Requirements:\n- PostgreSQL\n- Docker\n", &[]);
        let exact = cand("Asha Rao\n4 years of PostgreSQL and Docker.");
        let close = cand("Bina Das\n4 years of MySQL and Docker.");
        let none = cand("Chetan Roy\n4 years of Excel and Docker.");
        let (e, c, n) = (score(&jd, &exact), score(&jd, &close), score(&jd, &none));
        assert!(e.score > c.score && c.score > n.score, "{} {} {}", e.score, c.score, n.score);
        assert!(c.reasons.iter().any(|r| r.contains("knows mysql") && r.contains("postgresql")), "{:?}", c.reasons);
    }

    #[test]
    fn meaning_match_blends_by_weight() {
        let mut r = ScoreResult { score: 50.0, ..Default::default() };
        blend_semantic_weighted(&mut r, 0.9, 0.2, "Meaning match");
        assert_eq!(r.score, 60.0);
        assert_eq!(semantic_percent(0.2), 0.0);
        assert_eq!(semantic_percent(0.95), 100.0);
    }

    #[test]
    fn blind_redaction() {
        let r = redact_for_blind("Asha Rao, she/her, asha@x.com, +91 9876543210, DOB: 01/02/1995, Married", "Asha Rao");
        assert!(!r.contains("Asha") && !r.contains("asha@") && !r.contains("9876") && !r.to_lowercase().contains("married"));
        assert!(!r.contains("1995"));
    }
}
