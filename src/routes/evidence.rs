use axum::response::Json;
use serde_json::{json, Value};
use std::fs;

pub async fn get_evidence() -> Json<Value> {
    let sbom_components = fs::read_to_string("audit/sbom/sbom.cdx.json")
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| {
            v.get("components")
                .and_then(|c| c.as_array())
                .map(|a| a.len())
        })
        .unwrap_or(0);

    let (mut vulns, mut secrets, mut misconfigs) = (0usize, 0usize, 0usize);
    if let Ok(raw) = fs::read_to_string("audit/evidence/trivy-report.json") {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            if let Some(results) = val.get("Results").and_then(|r| r.as_array()) {
                for r in results {
                    vulns += r
                        .get("Vulnerabilities")
                        .and_then(|x| x.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    secrets += r
                        .get("Secrets")
                        .and_then(|x| x.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                    misconfigs += r
                        .get("Misconfigurations")
                        .and_then(|x| x.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0);
                }
            }
        }
    }

    let network_map: Value = fs::read_to_string("audit/evidence/network-map.json")
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({"mappings": []}));

    Json(json!({
        "node_id": "MCORE-FDR-AIS-001",
        "sbom_cdx_components": sbom_components,
        "trivy": {
            "critical_high_vulns": vulns,
            "secrets_detected": secrets,
            "misconfigurations": misconfigs
        },
        "network_map": network_map.get("mappings").cloned().unwrap_or(json!([])),
        "secrets_policy": "REDACTED_BY_DESIGN"
    }))
}
