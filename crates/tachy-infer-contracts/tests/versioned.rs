use tachy_infer_contracts::validate_inference_contract_refs;

#[test]
fn unknown_versions_do_not_enable_execution() {
    let plan = format!("tachy-infer:infer-plan:p@v1#sha256={}", "a".repeat(64));
    let backend = format!("tachy-infer:backend-variant:b@v1#sha256={}", "b".repeat(64));
    assert!(validate_inference_contract_refs(&plan, &backend).is_ok());
    assert!(validate_inference_contract_refs(&plan.replace("@v1", "@v9"), &backend).is_err());
    assert!(validate_inference_contract_refs(&plan, &backend.replace("@v1", "@v9")).is_err());
}
