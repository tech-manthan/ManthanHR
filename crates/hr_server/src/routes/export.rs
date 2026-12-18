use crate::audit;
use crate::auth::{CurrentUser, Role};
use crate::error::{ApiError, ApiResult};
use crate::routes::jobs::{ranked_for, RankQuery, RankedApp};
use crate::state::AppState;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::Response;
use rust_xlsxwriter::{Format, Workbook};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

#[derive(Deserialize)]
pub struct ExportQuery {
    pub format: Option<String>,
    /// Comma-separated stages to include; all when left out.
    pub stages: Option<String>,
    pub min_score: Option<f64>,
}

const HEADERS: &[&str] = &["Rank", "Name", "Email", "Phone", "Location", "Years", "Score", "Stage", "Matched skills", "Missing skills", "Why", "Source", "Profile", "Open to work", "Consent", "Applied"];

fn row(i: usize, r: &RankedApp) -> Vec<String> {
    let list = |k: &str| r.score_detail[k].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", ")).unwrap_or_default();
    let mut matched = list("matched_required");
    let nice = list("matched_nice");
    if !nice.is_empty() { matched = if matched.is_empty() { nice } else { format!("{matched}, {nice}") }; }
    vec![
        (i + 1).to_string(),
        r.name.clone(),
        r.email.clone().unwrap_or_default(),
        r.phone.clone().unwrap_or_default(),
        r.location.clone().unwrap_or_default(),
        r.years_experience.map(|y| y.to_string()).unwrap_or_default(),
        format!("{:.1}", r.score),
        r.stage.clone(),
        matched,
        list("missing_required"),
        r.score_detail["reasons"].as_array().map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join("; ")).unwrap_or_default(),
        r.source.clone(),
        r.profile_url.clone().unwrap_or_default(),
        if r.open_to_work { "Yes" } else { "" }.into(),
        if r.consent { "Yes" } else { "No" }.into(),
        r.applied_at.format("%Y-%m-%d").to_string(),
    ]
}

/// Spreadsheet apps run text starting with = + - @ as a formula. Prefix it
/// so a resume cannot plant a formula in HR's spreadsheet.
pub fn safe_cell(s: &str) -> String {
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{s}") } else { s.to_string() }
}

pub async fn export(State(st): State<AppState>, me: CurrentUser, Path(id): Path<Uuid>, Query(q): Query<ExportQuery>) -> ApiResult<Response> {
    me.require(Role::Recruiter)?;
    let job = crate::intake::load_job(&st, me.org_id, id).await?;
    let mut rows = ranked_for(&st, &me, id, &RankQuery { stage: None, min_score: q.min_score, q: None }).await?;
    if let Some(s) = &q.stages {
        let wanted: Vec<&str> = s.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
        if !wanted.is_empty() {
            rows.retain(|r| wanted.contains(&r.stage.as_str()));
        }
    }
    let fmt = q.format.unwrap_or_else(|| "xlsx".into());
    let base: String = job.title.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let (bytes, ct, ext) = match fmt.as_str() {
        "csv" => {
            let mut w = csv::Writer::from_writer(vec![]);
            w.write_record(HEADERS).map_err(anyhow::Error::from)?;
            for (i, r) in rows.iter().enumerate() {
                w.write_record(row(i, r).iter().map(|c| safe_cell(c))).map_err(anyhow::Error::from)?;
            }
            (w.into_inner().map_err(|e| anyhow::anyhow!("{e}"))?, "text/csv; charset=utf-8", "csv")
        }
        "xlsx" => {
            me.require_flag("export.xlsx")?;
            let mut wb = Workbook::new();
            let ws = wb.add_worksheet();
            ws.set_name("Shortlist").map_err(anyhow::Error::from)?;
            let bold = Format::new().set_bold();
            for (c, h) in HEADERS.iter().enumerate() {
                ws.write_string_with_format(0, c as u16, *h, &bold).map_err(anyhow::Error::from)?;
            }
            for (i, r) in rows.iter().enumerate() {
                for (c, v) in row(i, r).iter().enumerate() {
                    let rr = (i + 1) as u32;
                    if c == 0 || c == 6 {
                        ws.write_number(rr, c as u16, v.parse::<f64>().unwrap_or(0.0)).map_err(anyhow::Error::from)?;
                    } else {
                        ws.write_string(rr, c as u16, safe_cell(v)).map_err(anyhow::Error::from)?;
                    }
                }
            }
            ws.autofit();
            (wb.save_to_buffer().map_err(anyhow::Error::from)?, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx")
        }
        _ => return Err(ApiError::bad_request("Format must be csv or xlsx.")),
    };
    audit::log(&st.pool, me.org_id, Some(me.id), "job.exported", "job", Some(id.to_string()), json!({ "format": ext, "rows": rows.len(), "stages": q.stages })).await?;
    Ok(Response::builder()
        .header(header::CONTENT_TYPE, ct)
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{base}_shortlist.{ext}\""))
        .body(Body::from(bytes))
        .unwrap())
}
