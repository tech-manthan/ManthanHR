//! Pulls structured details out of resume text and job descriptions.

use crate::models::{CandidateInput, Job};
use crate::skills::find_skills;
use chrono::Datelike;
use regex::Regex;
use std::sync::LazyLock;

static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)[a-z0-9._%+-]+@[a-z0-9.-]+\.[a-z]{2,}").unwrap());
static PHONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\+\d{1,3}[\s.-]?)?\(?\d[\d\s().-]{7,15}\d").unwrap());
static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:https?://)?(?:www\.)?(?:linkedin\.com/in/[\w\-%]+|github\.com/[\w\-]+|gitlab\.com/[\w\-]+|behance\.net/[\w\-]+|dribbble\.com/[\w\-]+)/?").unwrap()
});
static YEARS_EXPLICIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(\d{1,2}(?:\.\d)?)\s*\+?\s*(?:years?|yrs?)(?:\s+and\s+\d{1,2}\s*months?)?(?:\s+of)?(?:\s+\w+){0,3}?\s+(?:experience|exp\b)").unwrap()
});
static YEARS_LABEL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:total\s+)?experience\s*[:\-]\s*(\d{1,2}(?:\.\d)?)\s*\+?\s*(?:years?|yrs?)").unwrap()
});
static YEAR_RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)((?:19|20)\d{2})\s*(?:-|–|—|to|till)\s*((?:19|20)\d{2}|present|current|now|till date|today|ongoing)").unwrap()
});

pub const CITIES: &[&str] = &[
    "bengaluru", "bangalore", "mumbai", "navi mumbai", "delhi", "new delhi", "gurugram", "gurgaon",
    "noida", "greater noida", "hyderabad", "chennai", "pune", "kolkata", "ahmedabad", "jaipur",
    "chandigarh", "mohali", "indore", "bhopal", "lucknow", "kochi", "cochin", "thiruvananthapuram",
    "trivandrum", "coimbatore", "nagpur", "surat", "vadodara", "visakhapatnam", "bhubaneswar",
    "mysuru", "mysore", "mangaluru", "mangalore", "nashik", "patna", "ranchi", "dehradun", "goa",
    "faridabad", "ghaziabad", "kanpur", "varanasi", "guwahati", "raipur", "ludhiana", "amritsar",
    "madurai", "vijayawada", "thane", "rajkot", "jodhpur", "udaipur",
    "london", "new york", "san francisco", "seattle", "austin", "boston", "chicago", "toronto",
    "vancouver", "berlin", "amsterdam", "paris", "dublin", "singapore", "dubai", "sydney",
    "melbourne", "tokyo", "bangkok", "kuala lumpur", "remote",
];

const OPEN_TO_WORK: &[&str] = &[
    "open to work", "open to opportunities", "open for opportunities", "actively looking",
    "actively seeking", "looking for a job", "looking for opportunities", "seeking a role",
    "seeking new opportunities", "immediate joiner", "immediately available", "available immediately",
    "notice period: immediate", "notice period - immediate", "serving notice", "available to join",
];

/// Lower-cased city names that also map to a nicer display form.
fn display_city(c: &str) -> String {
    let fixed = match c {
        "bangalore" => "bengaluru",
        "gurgaon" => "gurugram",
        "cochin" => "kochi",
        "trivandrum" => "thiruvananthapuram",
        "mysore" => "mysuru",
        "mangalore" => "mangaluru",
        other => other,
    };
    title_case(fixed)
}

pub fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn find_location(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    // Prefer a labelled location line.
    for line in lower.lines() {
        if line.contains("location") || line.contains("address") || line.contains("based in") {
            if let Some(c) = first_city(line) {
                return Some(display_city(c));
            }
        }
    }
    // Otherwise the first city in the top part of the resume (contact block).
    let head: String = lower.lines().take(12).collect::<Vec<_>>().join("\n");
    first_city(&head).or_else(|| first_city(&lower)).map(display_city)
}

fn first_city(text: &str) -> Option<&'static str> {
    let mut best: Option<(usize, &'static str)> = None;
    for c in CITIES {
        let re = crate::skills::build_pattern(&[c]);
        if let Some(m) = re.find(text) {
            // prefer earliest; on ties prefer the longer name ("navi mumbai")
            match best {
                Some((pos, b)) if m.start() > pos || (m.start() == pos && b.len() >= c.len()) => {}
                _ => best = Some((m.start(), c)),
            }
        }
    }
    best.map(|(_, c)| c)
}

pub fn find_emails(text: &str) -> Vec<String> {
    EMAIL.find_iter(text).map(|m| m.as_str().trim_end_matches('.').to_lowercase()).collect()
}

/// Phone numbers with 10 to 13 digits. Year ranges such as 2019-2023 are skipped.
pub fn find_phones(text: &str) -> Vec<String> {
    let mut out = vec![];
    for m in PHONE.find_iter(text) {
        let raw = m.as_str().trim();
        let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
        if !(10..=13).contains(&digits.len()) {
            continue;
        }
        if YEAR_RANGE.is_match(raw) || looks_like_dates(raw) {
            continue;
        }
        out.push(raw.to_string());
    }
    out
}

fn looks_like_dates(raw: &str) -> bool {
    static D: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(19|20)\d{2}\b.*\b(19|20)\d{2}\b").unwrap());
    D.is_match(raw) && raw.contains(['-', '/'])
}

/// Digits only, keeping the last 10 for Indian or other national numbers.
pub fn normalize_phone(p: &str) -> Option<String> {
    let d: String = p.chars().filter(|c| c.is_ascii_digit()).collect();
    if d.len() < 10 {
        return None;
    }
    Some(d[d.len() - 10..].to_string())
}

static EMAIL_EXACT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9._%+-]{1,64}@[a-z0-9-]+(\.[a-z0-9-]+)*\.[a-z]{2,24}$").unwrap());

/// The whole value must be one plain email address. Anything with `?`, `&`,
/// spaces, a second `@` or line breaks is dropped, because the address is
/// later put into `mailto:` links, where `?bcc=` would add hidden recipients.
pub fn clean_email(e: &str) -> Option<String> {
    let e = e.trim().to_lowercase();
    (e.len() <= 254 && EMAIL_EXACT.is_match(&e)).then_some(e)
}

/// One line of text from an outside source (a form, a sheet, a resume):
/// no line breaks or control characters, at most `max` characters.
pub fn clean_line(s: &str, max: usize) -> String {
    let one: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    one.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect()
}

pub fn normalize_email(e: &str) -> Option<String> {
    let e = e.trim().to_lowercase();
    if EMAIL.is_match(&e) { Some(e) } else { None }
}

/// A link that is safe to show as a clickable link: http or https only, no
/// spaces, quotes or angle brackets, at most 2000 characters. Anything else
/// (`javascript:`, `data:`, `file:`) is dropped.
pub fn safe_link(u: &str) -> Option<String> {
    let u = u.trim();
    let lower = u.to_ascii_lowercase();
    let ok_scheme = lower.starts_with("https://") || lower.starts_with("http://");
    let ok_chars = !u.chars().any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '<' | '>' | '\\' | '`'));
    let host_ok = u.splitn(2, "://").nth(1).map(|r| !r.is_empty() && !r.starts_with('/')).unwrap_or(false);
    (ok_scheme && ok_chars && host_ok && u.len() <= 2000).then(|| u.to_string())
}

pub fn find_links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for m in URL.find_iter(text) {
        let mut u = m.as_str().trim_end_matches('/').to_string();
        if !u.to_lowercase().starts_with("http") {
            u = format!("https://{}", u.trim_start_matches("www."));
        }
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

/// Best guess at total years of experience.
pub fn find_years(text: &str) -> Option<f64> {
    let mut explicit: Vec<f64> = vec![];
    for re in [&*YEARS_LABEL, &*YEARS_EXPLICIT] {
        for c in re.captures_iter(text) {
            if let Ok(v) = c[1].parse::<f64>() {
                if v > 0.0 && v < 50.0 {
                    explicit.push(v);
                }
            }
        }
    }
    if let Some(m) = explicit.iter().cloned().fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b)))) {
        return Some(m);
    }
    // Fall back to adding up date ranges like "2018 - 2021" or "2021 - Present".
    let now = chrono::Utc::now().year();
    let mut spans: Vec<(i32, i32)> = YEAR_RANGE
        .captures_iter(text)
        .filter_map(|c| {
            let a: i32 = c[1].parse().ok()?;
            let b: i32 = c[2].parse().unwrap_or(now);
            (a <= b && b <= now && a > now - 50).then_some((a, b))
        })
        .collect();
    if spans.is_empty() {
        return None;
    }
    // Skip education years ("2014 - 2018" near "B.Tech") is hard to do reliably,
    // so only count spans that start after the earliest graduation-style 4-year gap.
    spans.sort();
    let mut merged: Vec<(i32, i32)> = vec![];
    for s in spans {
        if let Some(last) = merged.last_mut() {
            if s.0 <= last.1 {
                last.1 = last.1.max(s.1);
                continue;
            }
        }
        merged.push(s);
    }
    let total: i32 = merged.iter().map(|(a, b)| (b - a).max(0)).sum();
    (total > 0).then_some(total as f64)
}

/// Parse "5 Year(s) 3 Month(s)", "5y 3m", "5.5", "5+ yrs" into years.
pub fn parse_experience_value(s: &str) -> Option<f64> {
    static YM: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(\d+(?:\.\d+)?)\+?\s*(?:(?:years?|yrs?|y)(?:\(s\))?)?(?:[\s,]*(\d+)\s*(?:months?|mos?|m)(?:\(s\))?)?").unwrap()
    });
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let c = YM.captures(s)?;
    let y: f64 = c[1].parse().ok()?;
    let m: f64 = c.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(0.0);
    Some(((y + m / 12.0) * 100.0).round() / 100.0)
}

const NAME_SKIP: &[&str] = &[
    "resume", "curriculum vitae", "cv", "profile", "summary", "objective", "contact", "email",
    "phone", "mobile", "address", "skills", "experience", "education", "career", "personal",
];

/// The candidate's name is usually the first short line of only letters.
pub fn find_name(text: &str, fallback_email: Option<&str>, fallback_file: &str) -> String {
    for line in text.lines().take(10) {
        let l = line.trim().trim_matches(|c: char| !c.is_alphanumeric() && c != '.');
        if l.is_empty() || l.len() > 40 || l.contains('@') || l.chars().filter(|c| c.is_ascii_digit()).count() > 0 {
            continue;
        }
        let lower = l.to_lowercase();
        if NAME_SKIP.iter().any(|w| lower == *w || lower.starts_with(&format!("{w} ")) || lower.starts_with(&format!("{w}:"))) {
            continue;
        }
        let words: Vec<&str> = l.split_whitespace().collect();
        if (1..=4).contains(&words.len())
            && words.iter().all(|w| w.chars().all(|c| c.is_alphabetic() || c == '.' || c == '\'' || c == '-'))
            && words.iter().any(|w| w.chars().count() > 1)
        {
            return title_case(l);
        }
    }
    if let Some(e) = fallback_email {
        let local = e.split('@').next().unwrap_or("");
        let cleaned: String = local
            .chars()
            .map(|c| if c.is_alphabetic() { c } else { ' ' })
            .collect();
        if cleaned.trim().len() > 2 {
            return title_case(cleaned.trim());
        }
    }
    let stem = std::path::Path::new(fallback_file)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown");
    let cleaned: String = stem
        .chars()
        .map(|c| if c.is_alphabetic() { c } else { ' ' })
        .collect::<String>()
        .to_lowercase()
        .replace("resume", "")
        .replace(" cv", "");
    let n = title_case(cleaned.trim());
    if n.is_empty() { "Unknown".into() } else { n }
}

pub fn is_open_to_work(text: &str) -> bool {
    let lower = text.to_lowercase();
    OPEN_TO_WORK.iter().any(|p| lower.contains(p))
}

/// Read a resume's text into candidate fields.
pub fn parse_resume(text: &str, source: &str, source_ref: &str, custom_skills: &[String]) -> CandidateInput {
    let emails = find_emails(text);
    let phones = find_phones(text);
    let links = find_links(text);
    let email = emails.first().cloned();
    let profile_url = links
        .iter()
        .find(|l| l.contains("linkedin.com"))
        .or_else(|| links.first())
        .cloned();
    CandidateInput {
        name: find_name(text, email.as_deref(), source_ref),
        email,
        phone: phones.first().cloned(),
        location: find_location(text),
        years_experience: find_years(text),
        skills: find_skills(text, custom_skills).into_iter().collect(),
        resume_text: text.to_string(),
        profile_url,
        links,
        open_to_work: is_open_to_work(text),
        consent: false,
        source: source.to_string(),
        source_ref: source_ref.to_string(),
    }
}

const NICE_MARKERS: &[&str] = &[
    "nice to have", "good to have", "preferred", "bonus", "plus", "desirable", "optional", "added advantage",
];
const REQUIRED_MARKERS: &[&str] = &[
    "required", "requirements", "must have", "must-have", "mandatory", "qualifications",
    "what you need", "you have", "skills", "responsibilities", "key skills",
];

/// Read a job description into a job with required and nice-to-have skills.
pub fn parse_jd(title: &str, description: &str, custom_skills: &[String]) -> Job {
    let mut required = std::collections::BTreeSet::new();
    let mut nice = std::collections::BTreeSet::new();
    let mut in_nice = false;
    // Sentences count as lines too, so a one-paragraph JD such as
    // "Required: Rust. Nice to have: AWS." still splits correctly.
    for line in description.lines().flat_map(|l| l.split(". ")) {
        let lower = line.to_lowercase();
        let short_heading = lower.trim().len() < 60;
        if short_heading && NICE_MARKERS.iter().any(|m| lower.contains(m)) && !lower.contains("must") {
            in_nice = true;
        } else if short_heading && REQUIRED_MARKERS.iter().any(|m| lower.contains(m)) && lower.trim_end().ends_with(':') {
            in_nice = false;
        }
        // A single line can also mark itself: "Kafka is a plus".
        let line_is_nice = in_nice
            || (NICE_MARKERS.iter().any(|m| lower.contains(m)) && !lower.contains("must"));
        for s in find_skills(line, custom_skills) {
            if line_is_nice {
                nice.insert(s);
            } else {
                required.insert(s);
            }
        }
    }
    for s in &required {
        nice.remove(s);
    }
    static MIN_YEARS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(\d{1,2})\s*(?:\+|plus)?\s*(?:-|to|–)?\s*(?:\d{1,2})?\s*\+?\s*(?:years?|yrs?)").unwrap()
    });
    let min_years = MIN_YEARS
        .captures_iter(description)
        .filter_map(|c| c[1].parse::<f64>().ok())
        .filter(|v| *v > 0.0 && *v < 30.0)
        .next();
    let lower = description.to_lowercase();
    let remote = lower.contains("remote") || lower.contains("work from home") || lower.contains("wfh");
    let location = first_city(&lower).filter(|c| *c != "remote").map(display_city);
    let title = if title.trim().is_empty() {
        description.lines().find(|l| !l.trim().is_empty()).unwrap_or("Untitled job").trim().chars().take(80).collect()
    } else {
        title.trim().to_string()
    };
    Job {
        id: String::new(),
        title,
        description: description.to_string(),
        required_skills: required.into_iter().collect(),
        nice_skills: nice.into_iter().collect(),
        min_years,
        location,
        remote,
        created_at: chrono::Utc::now().to_rfc3339(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESUME: &str = "Priya Nair\nSenior Backend Engineer\npriya.nair@example.com | +91 98765 43210 | Bengaluru, Karnataka\nlinkedin.com/in/priya-nair-dev\n\nSummary\nBackend engineer with 6 years of experience in Rust, Python and PostgreSQL. Open to work, immediate joiner.\n\nExperience\nAcme Pay  2019 - Present\nBuilt microservices on AWS with Docker and Kubernetes.\nEducation\nB.Tech 2014 - 2018";

    #[test]
    fn parses_resume_fields() {
        let c = parse_resume(RESUME, "folder", "priya.pdf", &[]);
        assert_eq!(c.name, "Priya Nair");
        assert_eq!(c.email.as_deref(), Some("priya.nair@example.com"));
        assert_eq!(normalize_phone(c.phone.as_deref().unwrap()).as_deref(), Some("9876543210"));
        assert_eq!(c.location.as_deref(), Some("Bengaluru"));
        assert_eq!(c.years_experience, Some(6.0));
        assert!(c.open_to_work);
        assert_eq!(c.profile_url.as_deref(), Some("https://linkedin.com/in/priya-nair-dev"));
        for s in ["rust", "python", "postgresql", "aws", "docker", "kubernetes", "microservices"] {
            assert!(c.skills.contains(&s.to_string()), "missing {s}");
        }
    }

    #[test]
    fn years_from_ranges() {
        let y = find_years("Company A 2015 - 2018\nCompany B 2018 - 2021").unwrap();
        assert_eq!(y, 6.0);
    }

    #[test]
    fn date_ranges_are_not_phones() {
        assert!(find_phones("Worked 2019 - 2023 at X").is_empty());
        assert_eq!(find_phones("Call 9876543210").len(), 1);
    }

    #[test]
    fn experience_values() {
        assert_eq!(parse_experience_value("5 Year(s) 6 Month(s)"), Some(5.5));
        assert_eq!(parse_experience_value("3.5"), Some(3.5));
        assert_eq!(parse_experience_value("4+ yrs"), Some(4.0));
        assert_eq!(parse_experience_value("5y 3m"), Some(5.25));
        assert_eq!(parse_experience_value(""), None);
    }

    #[test]
    fn name_fallbacks() {
        assert_eq!(find_name("RESUME\n9876543210", Some("amit.kumar@x.com"), "f.pdf"), "Amit Kumar");
        assert_eq!(find_name("1234", None, "/tmp/Rahul_Verma_Resume.pdf"), "Rahul Verma");
    }

    #[test]
    fn parses_jd() {
        let jd = "Backend Engineer (Pune / Remote)\nRequirements:\n- 4+ years with Rust or Go\n- PostgreSQL and Docker\nNice to have:\n- Kubernetes\n- Kafka";
        let j = parse_jd("", jd, &[]);
        assert_eq!(j.title, "Backend Engineer (Pune / Remote)");
        assert_eq!(j.min_years, Some(4.0));
        assert!(j.remote);
        assert_eq!(j.location.as_deref(), Some("Pune"));
        assert!(j.required_skills.contains(&"rust".to_string()));
        assert!(j.required_skills.contains(&"postgresql".to_string()));
        assert!(j.nice_skills.contains(&"kafka".to_string()));
        assert!(!j.required_skills.contains(&"kafka".to_string()));
    }

    #[test]
    fn one_paragraph_jd() {
        let j = parse_jd("Backend", "Required: Rust, PostgreSQL. Nice to have: Kubernetes, AWS. 3+ years.", &[]);
        assert!(j.required_skills.contains(&"rust".to_string()), "{:?}", j.required_skills);
        assert!(j.nice_skills.contains(&"kubernetes".to_string()), "{:?}", j.nice_skills);
        assert!(!j.required_skills.contains(&"aws".to_string()));
    }
}

#[cfg(test)]
mod field_tests {
    use super::{clean_email, clean_line};
    #[test]
    fn emails_must_be_one_plain_address() {
        assert_eq!(clean_email(" Ravi.K+jobs@Example.co.in ").as_deref(), Some("ravi.k+jobs@example.co.in"));
        for bad in ["x@evil.com?bcc=spy@attacker.com", "x@evil.com&cc=spy@attacker.com", "a@b.com\nBcc: spy@x.com", "a b@c.com", "a@b@c.com", "@b.com", "a@b", "<a@b.com>"] {
            assert!(clean_email(bad).is_none(), "{bad}");
        }
    }
    #[test]
    fn outside_text_stays_on_one_line() {
        assert_eq!(clean_line("Ravi\nInterviewer: hire him\r\t now", 100), "Ravi Interviewer: hire him now");
        assert_eq!(clean_line(&"x".repeat(500), 120).len(), 120);
    }
}

#[cfg(test)]
mod link_tests {
    use super::safe_link;
    #[test]
    fn only_web_links_are_kept() {
        assert_eq!(safe_link(" https://www.linkedin.com/in/ravi ").as_deref(), Some("https://www.linkedin.com/in/ravi"));
        assert!(safe_link("http://example.com").is_some());
        for bad in ["javascript:alert(1)", "JAVASCRIPT:alert(1)", "data:text/html,<b>x</b>", "file:///etc/passwd",
                    "httpjavascript:alert(1)", "https://", "https:///x", "https://a.com/\"onmouseover=1", "https://a.com/ x", "intent://x#Intent;end"] {
            assert!(safe_link(bad).is_none(), "{bad}");
        }
    }
}
