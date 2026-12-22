#![forbid(unsafe_code)]
use serde::Deserialize;
use std::{io, net::TcpListener};
use tachy_control_http::{object, port, respond};
use tachy_infer_contracts::correctness::CorrectnessContract;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct References {
    inference_plan_ref: String,
    backend_variant_ref: String,
}

fn handle(m: &str, p: &str, body: &[u8], actual_port: u16) -> (String, serde_json::Value) {
    if m == "GET" && p == "/healthz" {
        return (
            "200 OK".into(),
            serde_json::json!({"ok":true,"service":"tachy-infer","control_only":true,"port":actual_port,"execution_enabled":false}),
        );
    }
    if m == "GET" && p == "/v1/providers" {
        return (
            "200 OK".into(),
            serde_json::json!({"ok":true,"providers":["vllm","sglang","tensorrt-llm","tgi","deepspeed-fastgen"]}),
        );
    }
    if m == "GET" && p == "/v1/capabilities" {
        return (
            "200 OK".into(),
            serde_json::json!({"ok":true,"service":"tachy-infer","contract_version":"tachy-infer-capabilities.v0.1","source_revision":"tachy-infer-service-reference-v0.8","correctness_validation":"exact-description-v1","execution_enabled":false,"environment_epoch":"local-dev","contract_gate":"tachy-contract-ref","inference_plan":true,"backend_variant":true,"framework_processes":false,"provider_rpc":false,"gpu_kernels":false,"kv_binding":false,"providers":["vllm","sglang","tensorrt-llm","tgi","deepspeed-fastgen"]}),
        );
    }
    if m == "POST" && p == "/v1/infer-plans/validate" {
        if let Some(references) = object::<References>(body)
            && tachy_infer_contracts::validate_inference_contract_refs(
                &references.inference_plan_ref,
                &references.backend_variant_ref,
            )
            .is_ok()
        {
            return (
                "200 OK".into(),
                serde_json::json!({
                    "ok": true, "service": "tachy-infer", "contract_gate": "tachy-contract-ref",
                    "inference_plan_ref": references.inference_plan_ref,
                    "backend_variant_ref": references.backend_variant_ref,
                    "validation":"reference_shape_only", "execution_enabled":false, "error":null
                }),
            );
        }
        return (
            "422 Unprocessable Entity".into(),
            serde_json::json!({
                "ok":false, "service":"tachy-infer", "execution_enabled":false,
                "error":"invalid or incomplete inference contract references"
            }),
        );
    }
    if m == "POST" && p == "/v1/correctness-contracts/validate" {
        if let Some(contract) = object::<CorrectnessContract>(body)
            && let Ok(reference) = contract.contract_ref()
        {
            return (
                "200 OK".into(),
                serde_json::json!({
                    "ok":true, "service":"tachy-infer", "correctness_contract_ref":reference,
                    "validation":"description_only", "execution_enabled":false
                }),
            );
        }
        return (
            "422 Unprocessable Entity".into(),
            serde_json::json!({
                "ok":false, "service":"tachy-infer", "execution_enabled":false,
                "error":"invalid or unsupported correctness contract"
            }),
        );
    }
    (
        "404 Not Found".into(),
        serde_json::json!({"ok":false,"error":"not found"}),
    )
}

fn main() -> io::Result<()> {
    let port = port(std::env::var_os("TACHY_INFER_PORT").as_deref(), 7315)?;
    let bind = std::env::var_os("TACHY_INFER_BIND")
        .unwrap_or_else(|| "127.0.0.1".into())
        .into_string()
        .map_err(|_| io::Error::other("invalid bind address"))?;
    let listener = TcpListener::bind((bind.as_str(), port))?;
    let actual_port = listener.local_addr()?.port();
    eprintln!("tachy-infer-service listen={bind}:{actual_port}");
    for mut stream in listener.incoming().flatten() {
        let _ = respond(&mut stream, |m, p, body| handle(m, p, body, actual_port));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn description_is_not_deployment() {
        let path = "/v1/correctness-contracts/validate";
        let text = include_str!("../../../examples/correctness-contract.v1.json");
        let (code, payload) = handle("POST", path, text.as_bytes(), 17635);
        assert_eq!(code, "200 OK");
        assert_eq!(payload["execution_enabled"], false);
        assert_eq!(payload["validation"], "description_only");
        for bad in [
            text.replace("Exact", "Bounded"),
            text.replacen('{', r#"{"signature_verified":true,"#, 1),
            text.replacen('{', r#"{"mode":"Exact","#, 1),
        ] {
            assert!(
                handle("POST", path, bad.as_bytes(), 17635)
                    .0
                    .starts_with("422")
            );
        }
    }
    #[test]
    fn typed_pair_does_not_accept_duplicate_unknown_or_future_fields() {
        let plan = format!("tachy-infer:infer-plan:p@v1#sha256={}", "a".repeat(64));
        let variant = format!("tachy-infer:backend-variant:b@v1#sha256={}", "b".repeat(64));
        let pair = serde_json::json!({"inference_plan_ref":plan,"backend_variant_ref":variant})
            .to_string();
        let path = "/v1/infer-plans/validate";
        let (code, payload) = handle("POST", path, pair.as_bytes(), 17635);
        assert_eq!(code, "200 OK");
        assert_eq!(payload["validation"], "reference_shape_only");
        assert_eq!(payload["execution_enabled"], false);
        for bad in [
            pair.replacen('{', r#"{"inference_plan_ref":"bad","#, 1),
            pair.replacen('{', r#"{"extra":false,"#, 1),
            pair.replace("@v1", "@v2"),
            serde_json::json!([plan, variant]).to_string(),
        ] {
            let (status, result) = handle("POST", path, bad.as_bytes(), 17635);
            assert!(status.starts_with("422"));
            assert!(result.get("inference_plan_ref").is_none());
        }
    }

    #[test]
    fn preview_health_reports_bound_port_and_stays_disabled() {
        let (code, payload) = handle("GET", "/healthz", b"", 17635);
        assert_eq!(code, "200 OK");
        assert_eq!(payload["port"], 17635);
        assert_eq!(payload["execution_enabled"], false);
        assert_eq!(payload["control_only"], true);
    }
}
