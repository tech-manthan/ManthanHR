pub mod agency;
pub mod ai;
pub mod analytics;
pub mod approvals;
pub mod assessments;
pub mod applications;
pub mod auth;
pub mod billing;
pub mod boards;
pub mod calendar;
pub mod branding;
pub mod campaigns;
pub mod candidates;
pub mod careers_page;
pub mod checks;
pub mod export;
pub mod flags;
pub mod hris;
pub mod hooks;
pub mod intake;
pub mod interviews;
pub mod jobs;
pub mod mail;
pub mod matching;
pub mod org;
pub mod offers;
pub mod outreach;
pub mod public;
pub mod recordings;
pub mod referrals;
pub mod selfservice;
pub mod uploads;
pub mod twostep;
pub mod whatsapp;

use crate::state::AppState;
use axum::extract::DefaultBodyLimit;
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use serde_json::json;

/// The most a request may send outside the routes that take files.
pub const SMALL_BODY: usize = 1024 * 1024;

pub fn api() -> Router<AppState> {
    Router::new()
        .route("/health", get(|| async { Json(json!({ "ok": true })) }))
        .route("/auth/signup", post(auth::signup))
        .route("/auth/login", post(auth::login))
        .route("/auth/logout", post(auth::logout))
        .route("/auth/password", post(auth::change_password))
        .route("/careers-page", get(careers_page::get_page).put(careers_page::put_page))
        .route("/jobs/{id}/talent-pool", get(campaigns::talent_pool))
        .route("/jobs/{id}/campaigns", get(campaigns::list).post(campaigns::create))
        .route("/campaigns/{id}", get(campaigns::show))
        .route("/campaigns/{id}/people/{cid}", axum::routing::put(campaigns::mark))
        .route("/public/me/other-jobs", post(selfservice::other_jobs))
        .route("/jobs/{id}/questions", get(careers_page::get_job_questions).put(careers_page::put_job_questions))
        .route("/calendar", get(calendar::mine).delete(calendar::disconnect))
        .route("/calendar/connect", post(calendar::start))
        .route("/calendar/busy", post(calendar::busy))
        .route("/public/calendar-signin/callback", get(calendar::callback))
        .route("/auth/two-step", get(twostep::status))
        .route("/auth/two-step/verify", post(twostep::verify))
        .route("/auth/two-step/setup", post(twostep::setup))
        .route("/auth/two-step/confirm", post(twostep::confirm))
        .route("/auth/two-step/off", post(twostep::turn_off))
        .route("/users/{id}/two-step/reset", post(twostep::admin_reset))
        .route("/bootstrap", get(auth::bootstrap))
        .route("/org", get(org::get_org).patch(org::patch_org))
        .route("/org/webhook-secret", get(org::webhook_secret))
        .route("/uploads", get(uploads::list).post(uploads::create))
        .route("/uploads/{id}", get(uploads::get).delete(uploads::cancel))
        .route("/uploads/{id}/links", post(uploads::links))
        .route("/uploads/{id}/complete", post(uploads::complete))
        .route("/users", get(org::list_users).post(org::create_user))
        .route("/users/{id}", patch(org::patch_user))
        .route("/audit", get(org::audit_log))
        .route("/flags", get(flags::list))
        .route("/flags/{key}", put(flags::set).delete(flags::clear))
        .route("/jobs", get(jobs::list).post(jobs::create))
        .route("/jobs/parse", post(jobs::parse_preview))
        .route("/jobs/{id}", get(jobs::get).patch(jobs::patch).delete(jobs::delete))
        .route("/jobs/{id}/rescore", post(jobs::rescore))
        .route("/jobs/{id}/applications", get(jobs::applications).post(applications::add_to_job))
        .route("/jobs/{id}/export", get(export::export))
        .route("/applications/{id}/stage", put(applications::set_stage))
        .route("/applications/{id}/history", get(applications::history))
        .route("/applications/{id}/draft", post(outreach::draft))
        .route("/templates", get(outreach::list).post(outreach::create))
        .route("/templates/{id}", put(outreach::update).delete(outreach::delete))
        .route("/candidates", get(candidates::list))
        .route("/talent/search", get(matching::search))
        .route("/candidates/merge-duplicates", post(candidates::merge_duplicates))
        .route("/candidates/{id}", get(candidates::get).patch(candidates::patch).delete(candidates::erase))
        .route("/candidates/{id}/files/{fid}", get(candidates::download_file))
        .route("/intake/sources", get(intake::list_sources))
        .route("/intake/sources/imap", post(intake::create_imap))
        .route("/intake/sources/{id}", patch(intake::patch_source).delete(intake::delete_source))
        .route("/intake/sources/{id}/run", post(intake::run_source))
        .route("/intake/log", get(intake::log))
        .route("/intake/mail-signin/providers", get(mail::providers))
        .route("/intake/mail-signin/{id}/start", post(mail::start))
        .route("/intake/mail-signin/{id}", get(mail::show))
        .route("/intake/mail-signin/{id}/finish", post(mail::finish))
        .route("/public/mail-signin/callback", get(mail::callback))
        .route("/intake/keys", get(hooks::list_keys).post(hooks::create_key))
        .route("/intake/keys/{id}", axum::routing::delete(hooks::revoke_key))
        .route("/interviews", get(interviews::list).post(interviews::create))
        .route("/interviews/{id}", get(interviews::get).patch(interviews::patch))
        .route("/interviews/{id}/calendar.ics", get(interviews::ics))
        .route("/interviews/{id}/join", post(interviews::join))
        .route("/interviews/{id}/consent", post(interviews::my_consent))
        .route("/interviews/{id}/participants/{pid}/link", post(interviews::new_link))
        .route("/interviews/{id}/scorecard", put(interviews::submit_scorecard))
        .route("/interviews/{id}/scorecards", get(interviews::scorecards))
        .route("/scorecard-templates", get(interviews::list_scorecard_templates).post(interviews::create_scorecard_template))
        .route("/interviews/{id}/notes", get(ai::interview_notes))
        .route("/interviews/{id}/recordings", get(recordings::list))
        .route("/interviews/{id}/recording/start", post(recordings::start))
        .route("/interviews/{id}/recording/stop", post(recordings::stop))
        .route("/recordings/{id}", axum::routing::delete(recordings::delete))
        .route("/recordings/{id}/play", get(recordings::play))
        // Playback pieces. The signed link in the address is the permission.
        .route("/media/{token}/{*path}", get(recordings::media))
        .route("/public/livekit/webhook", post(recordings::webhook))
        .route("/ai/providers", get(ai::list_providers).post(ai::create_provider))
        .route("/ai/providers/{id}", put(ai::update_provider).delete(ai::delete_provider))
        .route("/ai/providers/{id}/test", post(ai::test_provider))
        .route("/ai/agents", get(ai::list_agents).post(ai::create_agent))
        .route("/ai/agents/{id}", put(ai::update_agent))
        .route("/agent/sessions/{room}", get(ai::agent_session))
        .route("/public/interviews/{token}", get(interviews::public_info))
        .route("/public/interviews/{token}/consent", post(interviews::public_consent))
        .route("/public/interviews/{token}/join", post(interviews::public_join))
        .route("/public/careers/{slug}", get(public::careers))
        .route("/public/careers/{slug}/jobs/{job_id}", get(public::careers_job))
        .route("/public/careers/{slug}/feed.xml", get(boards::feed_xml))
        .route("/public/careers/{slug}/feed.json", get(boards::feed_json))
        .route("/job-boards", get(boards::list_boards).post(boards::create_board))
        .route("/job-boards/{id}", axum::routing::delete(boards::delete_board))
        .route("/jobs/{id}/postings", get(boards::list_postings).post(boards::post_job))
        .route("/jobs/{id}/postings/{pid}", axum::routing::delete(boards::take_down))
        .route("/whatsapp/account", get(whatsapp::get_account).put(whatsapp::put_account).delete(whatsapp::delete_account))
        .route("/candidates/{id}/whatsapp", get(whatsapp::thread).post(whatsapp::send))
        .route("/candidates/{id}/whatsapp/consent", put(whatsapp::set_consent))
        .route("/public/whatsapp/webhook", get(whatsapp::verify).post(whatsapp::webhook))
        .route("/agencies", get(agency::list).post(agency::create))
        .route("/agencies/{id}", patch(agency::patch).delete(agency::delete))
        .route("/agencies/{id}/users", post(agency::invite))
        .route("/agencies/{id}/users/{uid}", axum::routing::delete(agency::remove_user))
        .route("/agencies/{id}/jobs", put(agency::set_jobs))
        .route("/agencies/{id}/submissions", get(agency::submissions))
        .route("/analytics", get(analytics::report))
        .route("/hiring-costs", get(analytics::list_costs).post(analytics::add_cost))
        .route("/hiring-costs/{id}", axum::routing::delete(analytics::delete_cost))
        .route("/approvals", get(approvals::list).post(approvals::request))
        .route("/approvals/{id}/decide", post(approvals::decide))
        .route("/offer-templates", get(offers::list_templates).post(offers::create_template))
        .route("/offer-templates/{id}", put(offers::update_template).delete(offers::delete_template))
        .route("/applications/{id}/offers", get(offers::list_for_application).post(offers::create))
        .route("/offers/{id}", patch(offers::update))
        .route("/offers/{id}/send", post(offers::send))
        .route("/offers/{id}/withdraw", post(offers::withdraw))
        .route("/esign", get(offers::get_esign).put(offers::put_esign).delete(offers::delete_esign))
        .route("/public/offer", post(offers::public_view))
        .route("/public/offer/respond", post(offers::public_respond))
        .route("/public/esign/callback", post(offers::callback))
        .route("/referrals/me", get(referrals::mine))
        .route("/referrals", get(referrals::all))
        .route("/referrals/{id}/{action}", post(referrals::set_bonus))
        .route("/candidates/{id}/self-service-link", post(selfservice::link_for))
        .route("/candidates/{id}/export-data", get(selfservice::export_person))
        .route("/data-requests", get(selfservice::list_requests))
        .route("/data-requests/{id}", post(selfservice::close_request))
        .route("/public/me", post(selfservice::page))
        .route("/public/me/request", post(selfservice::ask))
        .route("/applications/{id}/booking", post(selfservice::offer_times))
        .route("/public/book", post(selfservice::booking_page))
        .route("/public/book/pick", post(selfservice::pick))
        .route("/assessments", get(assessments::list).post(assessments::create))
        .route("/assessments/{id}", axum::routing::delete(assessments::delete))
        .route("/applications/{id}/assessments", get(assessments::results).post(assessments::send))
        .route("/assessment-results/{id}/review", post(assessments::review))
        .route("/public/test", post(assessments::public_view))
        .route("/public/test/start", post(assessments::public_start))
        .route("/public/test/submit", post(assessments::public_submit))
        .route("/applications/{id}/checks", get(checks::list))
        .route("/applications/{id}/references", post(checks::ask_reference))
        .route("/applications/{id}/background-check", post(checks::ask_background))
        .route("/background-checks/partner", get(checks::get_bgv).put(checks::put_bgv))
        .route("/public/reference", post(checks::public_reference))
        .route("/public/reference/answer", post(checks::public_answer))
        .route("/public/checks/callback", post(checks::callback))
        .route("/billing", get(billing::overview))
        .route("/billing/checkout", post(billing::checkout))
        .route("/billing/cancel", post(billing::cancel))
        .route("/public/billing/razorpay", post(billing::razorpay_webhook))
        .route("/public/billing/stripe", post(billing::stripe_webhook))
        .route("/licence", get(licence_status))
        .route("/branding", get(branding::get).put(branding::put))
        .route("/public/logo/{slug}", get(branding::logo))
        .route("/public/domain", get(branding::by_host))
        .route("/public/domain-check", get(branding::domain_check))
        .route("/hris", get(hris::get).put(hris::put).delete(hris::delete))
        .route("/hris/sync", post(hris::sync))
        .route("/hris/directory", get(hris::directory))
        .route("/agency/join", post(agency::join))
        .route("/agency/login", post(agency::login))
        .route("/agency/logout", post(agency::logout))
        .route("/agency/me", get(agency::me))
        .route("/agency/jobs", get(agency::my_jobs))
        .route("/agency/submissions", get(agency::my_submissions))
        // Most requests are small JSON. Keeping their limit low stops anyone
        // from tying up memory with huge bodies on doors anyone can reach.
        .layer(DefaultBodyLimit::max(SMALL_BODY))
        // Routes that take resumes get room for them; each file is still
        // checked against the company's limits.max_upload_mb.
        // Small batches in one request. Bigger files go up in pieces through
        // /uploads, so no request ever carries more than about 50 MB.
        .merge(Router::new()
            .route("/jobs/{id}/upload", post(intake::upload))
            .layer(DefaultBodyLimit::max(52 * 1024 * 1024)))
        // One piece of a large upload (local disk). The handler streams it to
        // disk and refuses anything past the piece's exact size.
        .route("/uploads/{id}/parts/{n}", put(uploads::put_part))
        .merge(Router::new()
            .route("/jobs/{id}/import", post(intake::import_table))
            .route("/public/intake", post(hooks::submit))
            .layer(DefaultBodyLimit::max(50 * 1024 * 1024)))
        .merge(Router::new()
            .route("/public/careers/{slug}/jobs/{job_id}/apply", post(public::apply))
            .route("/agency/jobs/{id}/submit", post(agency::submit))
            .route("/referrals/refer", post(referrals::refer))
            .route("/public/me/resume", post(selfservice::new_resume))
            .route("/branding/logo", post(branding::upload_logo))
            .layer(DefaultBodyLimit::max(52 * 1024 * 1024)))
        .merge(Router::new()
            .route("/agent/sessions/{room}/notes", post(ai::agent_note))
            .layer(DefaultBodyLimit::max(4 * 1024 * 1024)))
        .fallback(|| async { crate::error::ApiError::not_found("API route") })
}


/// Whether this self-hosted server's licence is valid, and until when.
async fn licence_status(axum::extract::State(st): axum::extract::State<crate::state::AppState>, me: crate::auth::CurrentUser) -> crate::error::ApiResult<Json<serde_json::Value>> {
    me.require(crate::auth::Role::Admin)?;
    Ok(Json(match crate::licence::status(&st.settings) {
        crate::licence::Status::None => json!({ "state": "none", "required": st.settings.licence_required }),
        crate::licence::Status::Valid(l) => json!({ "state": "valid", "licensee": l.licensee, "plan": l.plan, "expires": l.expires,
            "days_left": (l.expires - chrono::Utc::now().date_naive()).num_days() }),
        crate::licence::Status::Expired(l) => json!({ "state": "expired", "licensee": l.licensee, "plan": l.plan, "expires": l.expires }),
        crate::licence::Status::Invalid(why) => json!({ "state": "invalid", "why": why }),
    }))
}

/// Hold the company's row for the rest of this transaction, so two requests
/// that check a limit (open jobs, team size, owners) can't both pass at once.
pub async fn lock_org(tx: &mut sqlx::PgConnection, org_id: uuid::Uuid) -> crate::error::ApiResult<()> {
    sqlx::query("SELECT 1 FROM orgs WHERE id=$1 FOR UPDATE").bind(org_id).execute(&mut *tx).await?;
    Ok(())
}
