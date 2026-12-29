//! Feature flags and config values.
//!
//! Defaults come from `config/defaults.toml`. Values saved in the database
//! win over them, first match wins:
//!   user > company (org) > plan (database, then file) > platform > file default
//!
//! The web and desktop apps get the resolved values from
//! `GET /api/v1/bootstrap`, so switching something on or off needs no new
//! build or deploy.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgPool;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FlagKind {
    Feature,
    Config,
}

#[derive(Debug, Clone, Serialize)]
pub struct FlagDef {
    pub kind: FlagKind,
    pub default: Value,
    pub admin_editable: bool,
    pub description: String,
}

#[derive(Debug, Clone, Default)]
pub struct FlagDefaults {
    pub defs: BTreeMap<String, FlagDef>,
    pub plans: HashMap<String, HashMap<String, Value>>,
    pub billing: std::collections::BTreeMap<String, BillingPlan>,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(default)]
    flags: BTreeMap<String, RawFlag>,
    #[serde(default)]
    plans: HashMap<String, HashMap<String, toml::Value>>,
    #[serde(default)]
    billing: std::collections::BTreeMap<String, BillingPlan>,
}

/// A plan the hosted service sells, with its prices and the payment
/// providers' own ids for it.
#[derive(Deserialize, Debug, Clone, serde::Serialize, Default)]
pub struct BillingPlan {
    pub name: String,
    #[serde(default)]
    pub inr_month: i64,
    #[serde(default)]
    pub usd_month: i64,
    #[serde(default)]
    pub razorpay_plan_id: String,
    #[serde(default)]
    pub stripe_price_id: String,
}

#[derive(Deserialize)]
struct RawFlag {
    kind: FlagKind,
    default: toml::Value,
    #[serde(default)]
    admin_editable: bool,
    #[serde(default)]
    description: String,
}

fn to_json(v: toml::Value) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

impl FlagDefaults {
    pub fn load(path: &Path) -> Result<FlagDefaults> {
        let raw = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(&raw)
    }

    pub fn parse(raw: &str) -> Result<FlagDefaults> {
        let f: RawFile = toml::from_str(raw).context("parsing flag defaults")?;
        let mut out = FlagDefaults::default();
        out.billing = f.billing.clone();
        for (k, r) in f.flags {
            let default = to_json(r.default);
            if r.kind == FlagKind::Feature && !default.is_boolean() {
                bail!("flag {k} is a feature, so its default must be true or false");
            }
            out.defs.insert(k, FlagDef { kind: r.kind, default, admin_editable: r.admin_editable, description: r.description });
        }
        for (plan, vals) in f.plans {
            let mut m = HashMap::new();
            for (k, v) in vals {
                let v = to_json(v);
                out.check_value(&k, &v).with_context(|| format!("plan {plan}"))?;
                m.insert(k, v);
            }
            out.plans.insert(plan, m);
        }
        Ok(out)
    }

    /// A value must be the same type as the flag's default.
    pub fn check_value(&self, key: &str, v: &Value) -> Result<()> {
        let def = self.defs.get(key).with_context(|| format!("unknown flag {key}"))?;
        let same = match (&def.default, v) {
            (Value::Bool(_), Value::Bool(_)) => true,
            (Value::Number(_), Value::Number(_)) => true,
            (Value::String(_), Value::String(_)) => true,
            (Value::Array(_), Value::Array(_)) => true,
            (Value::Object(_), Value::Object(_)) => true,
            _ => false,
        };
        if !same {
            bail!("{key} needs a value like {}", def.default);
        }
        Ok(())
    }
}

/// The resolved value of every flag for one person, with where each came from.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Resolved {
    pub values: BTreeMap<String, Value>,
    pub sources: BTreeMap<String, String>,
}

impl Resolved {
    pub fn on(&self, key: &str) -> bool {
        self.values.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
    pub fn int(&self, key: &str, fallback: i64) -> i64 {
        self.values.get(key).and_then(Value::as_i64).unwrap_or(fallback)
    }
    pub fn str(&self, key: &str) -> String {
        self.values.get(key).and_then(Value::as_str).unwrap_or("").to_string()
    }
    pub fn list(&self, key: &str) -> Vec<String> {
        self.values
            .get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default()
    }
}

pub async fn resolve(pool: &PgPool, d: &FlagDefaults, org_id: Uuid, plan: &str, user_id: Option<Uuid>) -> Result<Resolved> {
    let rows: Vec<(String, String, String, Value)> = sqlx::query_as(
        "SELECT scope, scope_id, key, value FROM flag_values
         WHERE scope = 'platform'
            OR (scope = 'plan' AND scope_id = $1)
            OR (scope = 'org'  AND scope_id = $2)
            OR (scope = 'user' AND scope_id = $3)",
    )
    .bind(plan)
    .bind(org_id.to_string())
    .bind(user_id.map(|u| u.to_string()).unwrap_or_default())
    .fetch_all(pool)
    .await?;

    let mut by_scope: HashMap<&str, HashMap<String, Value>> = HashMap::new();
    for (scope, _, key, value) in &rows {
        by_scope.entry(scope.as_str()).or_default().insert(key.clone(), value.clone());
    }
    let empty = HashMap::new();
    let plan_file = d.plans.get(plan).unwrap_or(&empty);

    let mut out = Resolved::default();
    for (key, def) in &d.defs {
        let layers: [(&str, Option<&Value>); 5] = [
            ("user", by_scope.get("user").and_then(|m| m.get(key))),
            ("company", by_scope.get("org").and_then(|m| m.get(key))),
            ("plan", by_scope.get("plan").and_then(|m| m.get(key)).or_else(|| plan_file.get(key))),
            ("platform", by_scope.get("platform").and_then(|m| m.get(key))),
            ("default", Some(&def.default)),
        ];
        // A stored value of the wrong type (for example after a defaults
        // change) is skipped rather than breaking the app.
        let (src, val) = layers
            .into_iter()
            .find_map(|(s, v)| v.filter(|v| d.check_value(key, v).is_ok()).map(|v| (s, v.clone())))
            .unwrap_or(("default", def.default.clone()));
        out.values.insert(key.clone(), val);
        out.sources.insert(key.clone(), src.to_string());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_repo_defaults() {
        let d = FlagDefaults::load(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../config/defaults.toml"))).unwrap();
        assert!(d.defs.contains_key("intake.careers_page"));
        assert_eq!(d.plans["trial"]["limits.max_jobs"], serde_json::json!(3));
        assert!(d.check_value("intake.imap", &serde_json::json!(false)).is_ok());
        assert!(d.check_value("intake.imap", &serde_json::json!("no")).is_err());
        assert!(d.check_value("nope", &serde_json::json!(true)).is_err());
    }

    #[test]
    fn rejects_bad_feature_default() {
        assert!(FlagDefaults::parse("[flags.x]\nkind='feature'\ndefault=3\n").is_err());
    }
}
