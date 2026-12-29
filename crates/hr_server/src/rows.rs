//! Database rows and their conversion to the shared core types.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct OrgRow {
    pub id: Uuid,
    pub name: String,
    pub slug: String,
    pub plan: String,
    pub privacy_email: String,
    pub retention_days: i32,
    pub consent_text: String,
    pub brand_color: String,
    pub about: String,
    pub setup_complete: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct UserRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub email: String,
    pub name: String,
    pub role: String,
    pub active: bool,
    pub created_at: DateTime<Utc>,
    /// Two-step sign-in is on.
    pub two_step: bool,
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct JobRow {
    pub id: Uuid,
    pub org_id: Uuid,
    pub title: String,
    pub description: String,
    pub required_skills: Vec<String>,
    pub nice_skills: Vec<String>,
    pub min_years: Option<f64>,
    pub location: Option<String>,
    pub remote: bool,
    pub employment_type: String,
    pub status: String,
    pub on_careers_page: bool,
    pub created_by: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub department: Option<String>,
    pub hiring_manager: Option<String>,
}

impl JobRow {
    pub fn to_core(&self) -> hr_core::Job {
        hr_core::Job {
            id: self.id.to_string(),
            title: self.title.clone(),
            description: self.description.clone(),
            required_skills: self.required_skills.clone(),
            nice_skills: self.nice_skills.clone(),
            min_years: self.min_years,
            location: self.location.clone(),
            remote: self.remote,
            created_at: self.created_at.to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, FromRow)]
pub struct CandidateRow {
    pub id: Uuid,
    pub org_id: Uuid,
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
    pub consent_at: Option<DateTime<Utc>>,
    pub source: String,
    pub notes: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Asked not to be emailed about other jobs.
    pub no_other_jobs: bool,
}

pub const CANDIDATE_COLS: &str = "id, org_id, name, email, phone, location, years_experience, skills, resume_text, profile_url, links, open_to_work, consent, consent_at, source, notes, created_at, updated_at, no_other_jobs";
pub const JOB_COLS: &str = "id, org_id, title, description, required_skills, nice_skills, min_years, location, remote, employment_type, status, on_careers_page, created_by, created_at, updated_at, department, hiring_manager";
pub const ORG_COLS: &str = "id, name, slug, plan, privacy_email, retention_days, consent_text, brand_color, about, setup_complete, created_at";
pub const USER_COLS: &str = "id, org_id, email, name, role, active, created_at, EXISTS (SELECT 1 FROM user_totp t WHERE t.user_id = users.id AND t.confirmed_at IS NOT NULL) AS two_step";

impl CandidateRow {
    pub fn to_core(&self) -> hr_core::Candidate {
        hr_core::Candidate {
            id: self.id.to_string(),
            name: self.name.clone(),
            email: self.email.clone(),
            phone: self.phone.clone(),
            location: self.location.clone(),
            years_experience: self.years_experience,
            skills: self.skills.clone(),
            resume_text: self.resume_text.clone(),
            profile_url: self.profile_url.clone(),
            links: self.links.clone(),
            open_to_work: self.open_to_work,
            consent: self.consent,
            source: self.source.clone(),
            sources: vec![],
            notes: self.notes.clone(),
            created_at: self.created_at.to_rfc3339(),
            updated_at: self.updated_at.to_rfc3339(),
        }
    }
}
