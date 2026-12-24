//! Read one offline comparison on stdin. Never opens an engine or outputs
//! model identifiers from unchecked input. A match cannot activate serving.
use serde::Deserialize;
use serde_json::json;
use std::io::{self, Read};
use tachy_infer_contracts::preparation::{
    launch::Requirements,
    model::{Layout, Precision},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Comparison {
    now_ms: u64,
    requirements: Requirements,
    deployment: u64,
    observed: Layout,
    precision: Option<Precision>,
}

fn inspect() -> Option<bool> {
    const LIMIT: usize = 64 * 1024;
    let mut bytes = Vec::new();
    io::stdin()
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > LIMIT {
        return None;
    }
    let c: Comparison = serde_json::from_slice(&bytes).ok()?;
    let differences = c
        .requirements
        .compare(&c.observed, c.deployment, c.now_ms, c.precision);
    let plan = c.requirements.layout.plan().ok();
    println!(
        "{}",
        json!({
            "required":plan,
            "differences":differences,
            "requested_issues":c.requirements.layout.issues(c.precision),
            "runtime_issues":c.observed.issues(c.precision),
            "execution_allowed":false,
            "external_reuse":false
        })
    );
    Some(differences.is_empty())
}

fn main() {
    match inspect() {
        None => {
            eprintln!("expected a bounded, typed comparison");
            std::process::exit(2);
        }
        Some(false) => std::process::exit(1),
        Some(true) => {}
    }
}
