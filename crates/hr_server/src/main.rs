use anyhow::{bail, Result};
use hr_server::config::Settings;
use hr_server::{app, build_state, worker};
use rand::RngCore;
use tracing_subscriber::EnvFilter;

const HELP: &str = "hr-server: HR platform API server

Usage:
  hr-server [serve]                 run the API (and the worker, unless HR_EMBEDDED_WORKER=false)
  hr-server worker                  run only the background worker
  hr-server migrate                 apply database changes and exit
  hr-server gen-key                 print a new HR_SECRET_KEY
  hr-server licence keygen          print a new licence key pair (keep the private key secret)
  hr-server licence sign <private-key> <licensee> <plan> <expires YYYY-MM-DD>
                                    print a licence for a self-hosted customer
  hr-server flag <scope> <id> <key> <json-value>
                                    set a flag for a scope: platform (id ''), plan (plan name), org (company id), user
  hr-server flag-clear <scope> <id> <key>

Settings come from server.toml (or --config <file>) and environment variables:
  DATABASE_URL, HR_BIND, HR_DATA_DIR, HR_WEB_DIR, HR_DEFAULTS_FILE, HR_SECRET_KEY,
  HR_CORS_ORIGINS, HR_PUBLIC_URL, HR_EMBEDDED_WORKER, HR_OPEN_SIGNUP,
  HR_STORAGE (local or s3), HR_S3_ENDPOINT, HR_S3_PUBLIC_ENDPOINT, HR_S3_REGION,
  HR_S3_BUCKET, HR_S3_ACCESS_KEY, HR_S3_SECRET_KEY, HR_S3_PATH_STYLE,
  HR_PARSE_MEMORY_MB, HR_PARSE_SECONDS";

fn main() -> Result<()> {
    // The file reader runs as a child of this program, before any threads
    // start, so its memory limit covers only the reader.
    let raw: Vec<String> = std::env::args().collect();
    if raw.get(1).map(String::as_str) == Some("read-file") {
        std::process::exit(hr_server::sandbox::child_main(raw.get(2).map(String::as_str).unwrap_or("")));
    }
    tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(async_main())
}

async fn async_main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,tower_http=info,sqlx=warn"))).init();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut config = None;
    if let Some(i) = args.iter().position(|a| a == "--config") {
        if i + 1 >= args.len() { bail!("--config needs a file"); }
        config = Some(args.remove(i + 1));
        args.remove(i);
    }
    let cmd = args.first().map(String::as_str).unwrap_or("serve");
    if cmd == "help" || cmd == "--help" || cmd == "-h" {
        println!("{HELP}");
        return Ok(());
    }
    if cmd == "gen-key" {
        let mut k = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut k);
        println!("{}", hex::encode(k));
        return Ok(());
    }
    if cmd == "licence" {
        match args.get(1).map(String::as_str) {
            Some("keygen") => {
                let (sk, pk) = hr_server::licence::keygen();
                println!("private key (keep it secret, never on a customer's server): {sk}");
                println!("public key (HR_LICENCE_PUBLIC_KEY on every server):        {pk}");
            }
            Some("sign") => {
                let [_, _, sk, who, plan, expires] = args.as_slice() else { bail!("usage: hr-server licence sign <private-key> <licensee> <plan> <expires YYYY-MM-DD>") };
                let l = hr_server::licence::Licence { licensee: who.clone(), plan: plan.clone(), expires: expires.parse()?, issued: chrono::Utc::now().date_naive() };
                println!("{}", hr_server::licence::sign(sk, &l)?);
            }
            _ => bail!("usage: hr-server licence keygen | licence sign ..."),
        }
        return Ok(());
    }
    let mut settings = Settings::load(config.as_deref())?;
    if matches!(cmd, "serve" | "worker") && std::env::var("HR_PARSE_IN_PROCESS").ok().as_deref() != Some("true") {
        settings.parse_program = std::env::current_exe().ok();
    }
    let st = build_state(settings).await?;
    match cmd {
        "migrate" => {
            // build_state already brought the tables up to date.
            println!("Database is up to date.");
        }
        "worker" => {
            worker::run(st).await;
        }
        "serve" => {
            if st.settings.embedded_worker {
                tokio::spawn(worker::run(st.clone()));
            }
            let bind = st.settings.bind.clone();
            let listener = tokio::net::TcpListener::bind(&bind).await?;
            tracing::info!("listening on http://{bind}");
            axum::serve(listener, app(st).into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(async { let _ = tokio::signal::ctrl_c().await; }).await?;
        }
        "flag" => {
            let [_, scope, id, key, value] = args.as_slice() else { bail!("usage: hr-server flag <scope> <id> <key> <json-value>") };
            let v: serde_json::Value = serde_json::from_str(value)?;
            st.flags.check_value(key, &v)?;
            if !["platform", "plan", "org", "user"].contains(&scope.as_str()) { bail!("scope must be platform, plan, org or user"); }
            sqlx::query("INSERT INTO flag_values (scope, scope_id, key, value) VALUES ($1,$2,$3,$4)
                         ON CONFLICT (scope, scope_id, key) DO UPDATE SET value=EXCLUDED.value, updated_at=now()")
                .bind(scope).bind(id).bind(key).bind(&v).execute(&st.pool).await?;
            println!("Set {key} = {v} for {scope} {id}");
        }
        "flag-clear" => {
            let [_, scope, id, key] = args.as_slice() else { bail!("usage: hr-server flag-clear <scope> <id> <key>") };
            sqlx::query("DELETE FROM flag_values WHERE scope=$1 AND scope_id=$2 AND key=$3").bind(scope).bind(id).bind(key).execute(&st.pool).await?;
            println!("Cleared {key} for {scope} {id}");
        }
        other => bail!("unknown command {other}\n\n{HELP}"),
    }
    Ok(())
}
