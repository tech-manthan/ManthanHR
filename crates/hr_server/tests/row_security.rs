//! Row-level security: the database itself keeps companies apart, behind
//! the filters in the code.

mod common;
use common::*;
use serde_json::json;
use uuid::Uuid;

#[tokio::test]
async fn the_database_hides_other_companies_rows_from_a_request() {
    let s = start().await;
    let (a, _) = s.signup("RlsA").await;
    let (b, _) = s.signup("RlsB").await;
    let (oa, ob) = (org_of(&s, &a).await, org_of(&s, &b).await);
    let ja = make_job(&s, &a).await;
    let jb = make_job(&s, &b).await;
    add_resume(&s, &a, &ja, "Anil A", &format!("anil-{}@example.com", uniq()), "Rust and PostgreSQL for 5 years.").await;
    add_resume(&s, &b, &jb, "Bina B", &format!("bina-{}@example.com", uniq()), "Rust and Docker for 4 years.").await;

    // The server really works as the limited role.
    let (who,): (String,) = sqlx::query_as("SELECT current_user::text").fetch_one(&s.pool).await.unwrap();
    assert_eq!(who, "manthanhr_app");

    // A query with no company filter at all, run as company A, sees only A.
    let seen: Vec<(Uuid,)> = hr_server::db::with_org(Some(oa), async {
        sqlx::query_as("SELECT DISTINCT org_id FROM candidates").fetch_all(&s.pool).await.unwrap()
    }).await;
    assert_eq!(seen, vec![(oa,)]);
    let jobs: Vec<(Uuid,)> = hr_server::db::with_org(Some(oa), async {
        sqlx::query_as("SELECT DISTINCT org_id FROM jobs").fetch_all(&s.pool).await.unwrap()
    }).await;
    assert_eq!(jobs, vec![(oa,)]);
    // A's request can't read B's company row, change B's jobs or write rows for B.
    let other: Option<(Uuid,)> = hr_server::db::with_org(Some(oa), async {
        sqlx::query_as("SELECT id FROM orgs WHERE id=$1").bind(ob).fetch_optional(&s.pool).await.unwrap()
    }).await;
    assert!(other.is_none());
    let changed = hr_server::db::with_org(Some(oa), async {
        sqlx::query("UPDATE jobs SET title='taken over' WHERE org_id=$1").bind(ob).execute(&s.pool).await.unwrap().rows_affected()
    }).await;
    assert_eq!(changed, 0);
    let wrote = hr_server::db::with_org(Some(oa), async {
        sqlx::query("INSERT INTO audit_log (id, org_id, action, target_type) VALUES ($1,$2,'x','x')").bind(Uuid::new_v4()).bind(ob).execute(&s.pool).await
    }).await;
    assert!(wrote.is_err(), "writing a row for another company is refused");
    // Transactions get the same treatment.
    let n: i64 = hr_server::db::with_org(Some(ob), async {
        let mut tx = s.pool.begin().await.unwrap();
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM candidates WHERE org_id=$1").bind(oa).fetch_one(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        n
    }).await;
    assert_eq!(n, 0);
    // Background work (no company) still sees everything it needs.
    let (all,): (i64,) = sqlx::query_as("SELECT count(DISTINCT org_id) FROM candidates WHERE org_id = ANY($1)").bind(vec![oa, ob]).fetch_one(&s.pool).await.unwrap();
    assert_eq!(all, 2);
}

#[tokio::test]
async fn a_signed_in_request_runs_as_its_company() {
    let s = start().await;
    let (a, _) = s.signup("RlsC").await;
    let oa = org_of(&s, &a).await;
    // The company setting is set per request and doesn't stick to a connection.
    let b = s.ok("GET", "/bootstrap", Some(&a), None).await;
    assert_eq!(b["org"]["id"].as_str().unwrap().parse::<Uuid>().unwrap(), oa);
    let (left,): (String,) = sqlx::query_as("SELECT current_setting('app.org_id', true)").fetch_one(&s.pool).await.unwrap();
    assert_eq!(left, "", "a connection back in the pool is reset before its next use");
    // An expired or made-up token runs as no company and is refused as before.
    let (st, _) = s.call("GET", "/candidates", Some("hrs_00000000"), None).await;
    assert_eq!(st, reqwest::StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn every_company_table_has_row_security_on() {
    let s = start().await;
    let rows: Vec<(String, bool, bool)> = sqlx::query_as(
        "SELECT c.relname::text, c.relrowsecurity, c.relforcerowsecurity FROM pg_class c
         JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = 'public' AND c.relkind = 'r'
           AND (EXISTS (SELECT 1 FROM information_schema.columns k WHERE k.table_schema='public' AND k.table_name=c.relname AND k.column_name='org_id') OR c.relname = 'orgs')",
    ).fetch_all(&s.pool).await.unwrap();
    assert!(rows.len() >= 20, "{rows:?}");
    let off: Vec<&String> = rows.iter().filter(|r| !(r.1 && r.2)).map(|r| &r.0).collect();
    assert!(off.is_empty(), "tables without row security: {off:?}");
    let _ = json!({});
}
