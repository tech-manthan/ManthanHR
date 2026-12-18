//! Duplicate check: the same person arriving from two sources is merged into
//! one record, matched on email address or the last 10 digits of the phone.

use crate::models::{Candidate, CandidateInput};
use crate::parse::{normalize_email, normalize_phone};

/// Fill gaps in `ex` from `new`, keep the richer value where both exist.
pub fn merge_into(ex: &mut Candidate, new: &CandidateInput) {
    fn fill(slot: &mut Option<String>, v: &Option<String>) {
        if slot.as_deref().map(str::is_empty).unwrap_or(true) {
            if let Some(v) = v { if !v.is_empty() { *slot = Some(v.clone()); } }
        }
    }
    let weak_name = ex.name.is_empty() || ex.name == "Unknown" || !ex.name.contains(' ');
    if weak_name && new.name.contains(' ') && new.name != "Unknown" {
        ex.name = new.name.clone();
    }
    fill(&mut ex.email, &new.email);
    fill(&mut ex.phone, &new.phone);
    fill(&mut ex.location, &new.location);
    fill(&mut ex.profile_url, &new.profile_url);
    ex.years_experience = match (ex.years_experience, new.years_experience) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
    let mut skills: std::collections::BTreeSet<String> = ex.skills.drain(..).collect();
    skills.extend(new.skills.iter().cloned());
    ex.skills = skills.into_iter().collect();
    for l in &new.links {
        if !ex.links.contains(l) { ex.links.push(l.clone()); }
    }
    if new.resume_text.len() > ex.resume_text.len() {
        ex.resume_text = new.resume_text.clone();
    }
    ex.open_to_work |= new.open_to_work;
    ex.consent |= new.consent;
}

/// Keys used to spot the same person twice: normalised email and phone.
pub fn match_keys(email: Option<&str>, phone: Option<&str>) -> (Option<String>, Option<String>) {
    (email.and_then(normalize_email), phone.and_then(normalize_phone))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_fills_gaps_and_keeps_richer_name() {
        let mut ex = Candidate { name: "Ravi".into(), email: Some("ravi@x.com".into()), skills: vec!["rust".into()], ..Default::default() };
        let new = CandidateInput { name: "Ravi Kumar".into(), phone: Some("+91 98765 43210".into()), skills: vec!["docker".into()], years_experience: Some(4.0), ..Default::default() };
        merge_into(&mut ex, &new);
        assert_eq!(ex.name, "Ravi Kumar");
        assert_eq!(ex.phone.as_deref(), Some("+91 98765 43210"));
        assert_eq!(ex.skills, vec!["docker".to_string(), "rust".to_string()]);
        assert_eq!(ex.years_experience, Some(4.0));
    }

    #[test]
    fn keys_normalise() {
        let (e, p) = match_keys(Some(" RAVI@X.com "), Some("+91-98765-43210"));
        assert_eq!(e.as_deref(), Some("ravi@x.com"));
        assert_eq!(p.as_deref(), Some("9876543210"));
    }
}
