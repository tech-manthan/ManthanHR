use serde::{Deserialize, Serialize};

/// Hiring stages on the pipeline board, in board order.
pub const STAGES: &[&str] = &["New", "Shortlisted", "Contacted", "Interview", "Hired", "Rejected"];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Job {
    pub id: String,
    pub title: String,
    pub description: String,
    pub required_skills: Vec<String>,
    pub nice_skills: Vec<String>,
    pub min_years: Option<f64>,
    pub location: Option<String>,
    pub remote: bool,
    pub created_at: String,
}

/// A person found by any source, before it is stored.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct CandidateInput {
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub location: Option<String>,
    pub years_experience: Option<f64>,
    pub skills: Vec<String>,
    pub resume_text: String,
    pub profile_url: Option<String>,
    pub links: Vec<String>,
    pub open_to_work: bool,
    pub consent: bool,
    pub source: String,
    pub source_ref: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Candidate {
    pub id: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub location: Option<String>,
    pub years_experience: Option<f64>,
    pub skills: Vec<String>,
    pub resume_text: String,
    pub profile_url: Option<String>,
    pub links: Vec<String>,
    pub open_to_work: bool,
    pub consent: bool,
    pub source: String,
    pub sources: Vec<String>,
    pub notes: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScoreResult {
    pub score: f64,
    pub matched_required: Vec<String>,
    pub missing_required: Vec<String>,
    pub matched_nice: Vec<String>,
    pub reasons: Vec<String>,
}

/// One row of the ranked list for a job.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct RankedRow {
    pub rank: usize,
    pub candidate_id: String,
    pub name: String,
    pub email: Option<String>,
    pub phone: Option<String>,
    pub location: Option<String>,
    pub years_experience: Option<f64>,
    pub score: f64,
    pub stage: String,
    pub matched_skills: Vec<String>,
    pub missing_skills: Vec<String>,
    pub reasons: Vec<String>,
    pub source: String,
    pub profile_url: Option<String>,
    pub open_to_work: bool,
    pub consent: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ImportReport {
    pub added: usize,
    pub merged: usize,
    pub skipped: usize,
    pub failed: Vec<(String, String)>,
}

impl ImportReport {
    pub fn absorb(&mut self, other: ImportReport) {
        self.added += other.added;
        self.merged += other.merged;
        self.skipped += other.skipped;
        self.failed.extend(other.failed);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Template {
    pub id: String,
    pub name: String,
    pub subject: String,
    pub body: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Draft {
    pub to: String,
    pub subject: String,
    pub body: String,
    pub mailto: String,
}
