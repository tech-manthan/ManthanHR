// Shapes the server returns. Recorded from a running server.

export type Role = 'owner' | 'admin' | 'recruiter' | 'interviewer' | 'viewer';
export const ROLE_RANK: Record<Role, number> = { viewer: 0, interviewer: 1, recruiter: 2, admin: 3, owner: 4 };

export interface Org {
  id: string; name: string; slug: string; plan: string; privacy_email: string; retention_days: number;
  consent_text: string; brand_color: string; about: string; setup_complete: boolean; created_at: string;
}
export interface Me { id: string; email: string; name: string; role: Role; two_step?: boolean; two_step_setup_needed?: boolean }
export interface Bootstrap {
  api_version: number; careers_url: string; org: Org; user: Me; roles: Role[]; stages: string[];
  flags: Record<string, any>;
  permissions: { erase_candidates: boolean; export: boolean; manage_company: boolean; manage_jobs: boolean; move_candidates: boolean; view_audit: boolean };
}
export interface User { id: string; email: string; name: string; role: Role; active: boolean; created_at: string; two_step?: boolean }
export interface Flag { key: string; value: any; default: any; company_value: any; editable: boolean; kind: string; source: string; description: string }

export interface Job {
  id: string; title: string; description: string; required_skills: string[]; nice_skills: string[];
  min_years: number | null; location: string | null; remote: boolean; employment_type: string; status: string;
  on_careers_page: boolean; created_at: string; updated_at: string; department?: string | null; hiring_manager?: string | null;
  applicants?: number; by_stage?: Record<string, number>;
}
export interface ScoreDetail { matched_required: string[]; missing_required: string[]; matched_nice: string[]; reasons: string[]; score?: number }
export interface RankedApp {
  application_id: string; candidate_id: string; stage: string; score: number; score_detail: ScoreDetail;
  name: string; email: string | null; phone: string | null; location: string | null; years_experience: number | null;
  skills: string[]; source: string; profile_url: string | null; open_to_work: boolean; consent: boolean; applied_at: string;
}
export interface Candidate {
  id: string; name: string; email: string | null; phone: string | null; location: string | null;
  years_experience?: number | null; skills?: string[]; links: string[]; profile_url: string | null; open_to_work: boolean;
  consent: boolean; consent_at: string | null; notes: string; resume_text: string; created_at: string; source?: string;
}
export interface CandidateApp { id: string; job_id: string; job_title: string; score: number; score_detail: ScoreDetail; stage: string; answers?: { id: string; question: string; answer: string }[] }
export interface CandidateFile { id: string; filename: string; content_type: string; size_bytes: number; created_at: string }
export interface StageChange { at: string; by: string | null; from: string | null; to: string; note?: string }

export interface Template { id: string | null; name: string; channel: string; subject: string; body: string }
export interface Interview {
  id: string; application_id: string; title: string; starts_at: string; duration_min: number; mode: string; location: string;
  room_name: string; record: boolean; transcribe: boolean; agent_profile_id: string | null; scorecard_template: any; status: string; created_at: string;
}
export interface Participant { id: string; name: string; email: string; role: string; consent: boolean | null; consent_at: string | null; joined_at: string | null; user_id: string | null }
export interface Invite { email: string; link: string; name: string; participant_id: string; role: string }

export interface Provider { id: string; name: string; kind: string; purpose: string; base_url: string; has_key: boolean; models: string[]; enabled: boolean }
export interface ProviderKind { kind: string; purpose: string; default_url: string }
export interface AgentProfile {
  id: string; name: string; role: string; instructions: string; announce_text: string;
  llm_provider: string | null; llm_model: string; stt_provider: string | null; stt_model: string;
  tts_provider: string | null; tts_voice: string; speaks: boolean; enabled: boolean;
}
export interface IntakeKey { id: string; name: string; key_prefix: string; job_id: string | null; source_label: string; created_at: string; last_used_at: string | null; revoked_at: string | null }
export interface IntakeLog { id: string; source: string; job_id: string | null; item: string; outcome: string; message: string; candidate_id: string | null; at: string }
