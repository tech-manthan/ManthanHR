//! The database pool, and the company each request runs as.
//!
//! Every signed-in request runs inside [`with_org`], which tells Postgres the
//! company (the `app.org_id` setting) on every connection the request uses.
//! Row-level security (migration 0006) then hides other companies' rows from
//! that request, even if a query forgets its `WHERE org_id = ...`. Work with
//! no company set (background jobs, public pages) is not limited this way.

use anyhow::Result;
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{Executor, PgConnection};
use std::future::Future;
use uuid::Uuid;

tokio::task_local! {
    static ORG: Option<Uuid>;
}

/// Run `fut` as `org`: every query it makes sees only that company's rows.
pub async fn with_org<F: Future>(org: Option<Uuid>, fut: F) -> F::Output {
    ORG.scope(org, fut).await
}

/// The company the current task runs as, if any.
pub fn current_org() -> Option<Uuid> {
    ORG.try_with(|o| *o).ok().flatten()
}

pub const APP_ROLE: &str = "manthanhr_app";

async fn set_org(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    let org = current_org().map(|o| o.to_string()).unwrap_or_default();
    conn.execute(sqlx::query("SELECT set_config('app.org_id', $1, false)").bind(org)).await?;
    Ok(())
}

/// Does the database have the app role, and may this login work as it?
pub async fn app_role_usable(url: &str) -> bool {
    let Ok(pool) = PgPoolOptions::new().max_connections(1).connect(url).await else { return false };
    let ok: Option<(bool,)> = sqlx::query_as("SELECT pg_has_role(current_user, $1, 'MEMBER') OR (SELECT rolsuper FROM pg_roles WHERE rolname = current_user)")
        .bind(APP_ROLE).fetch_optional(&pool).await.unwrap_or(None);
    pool.close().await;
    ok.map(|r| r.0).unwrap_or(false)
}

/// The pool every part of the server uses. With `use_app_role`, each
/// connection works as the app role, which row security applies to even when
/// the login itself is a superuser (as in the Docker setup).
pub async fn pool(url: &str, use_app_role: bool, max: u32) -> Result<PgPool> {
    let pool = PgPoolOptions::new()
        .max_connections(max)
        // The hook below runs a query anyway, which shows a dead connection.
        .test_before_acquire(false)
        .after_connect(move |conn, _| Box::pin(async move {
            if use_app_role {
                conn.execute(format!("SET ROLE {APP_ROLE}").as_str()).await?;
            }
            set_org(conn).await
        }))
        .before_acquire(|conn, _| Box::pin(async move {
            set_org(conn).await?;
            Ok(true)
        }))
        .connect(url)
        .await?;
    Ok(pool)
}

/// Run the database changes with the login itself (the app role can't
/// change tables).
pub async fn migrate(url: &str) -> Result<()> {
    let admin = PgPoolOptions::new().max_connections(2).connect(url).await?;
    crate::MIGRATOR.run(&admin).await?;
    admin.close().await;
    Ok(())
}
