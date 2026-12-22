#!/usr/bin/env python3
"""Offline checks for Tachy Infer contract examples."""
from __future__ import annotations

import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
for path in sorted((ROOT / "schema").glob("*.json")):
    json.loads(path.read_text(encoding="utf-8"))
for path in sorted((ROOT / "examples").glob("*.json")):
    payload = json.loads(path.read_text(encoding="utf-8"))
    if path.name == "infer-contracts.json":
        for section in ("graph_artifact", "incremental_plan", "state_contract", "backend_variant"):
            if section not in payload:
                raise SystemExit(f"{path}: missing {section}")
        if not payload["state_contract"]["recoverability_set"]:
            raise SystemExit(f"{path}: empty recoverability set")
    else:
        schema = json.loads((ROOT / "schema" / path.name).read_text(encoding="utf-8"))
        if set(payload) != set(schema["required"]):
            raise SystemExit(f"{path}: incomplete contract")
    serialized = json.dumps(payload)
    for forbidden in ("gpu_pointer", "mr_handle", "qp_handle", "file_descriptor", "private_key", "secret_value", "request_text"):
        if forbidden in serialized:
            raise SystemExit(f"{path}: forbidden field {forbidden}")
print("Tachy Infer design checks passed")
