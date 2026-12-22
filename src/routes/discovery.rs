use axum::response::Json;
use regex::Regex;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use walkdir::WalkDir;

#[derive(Serialize)]
pub struct DiscoveredConfig {
    pub path: String,
    pub matched_keys: Vec<String>,
    pub hostnames: Vec<String>,
    pub sha256_short: String,
    pub secrets_redacted: bool,
}

#[derive(Serialize)]
pub struct DiscoveryResponse {
    pub scanned_roots: Vec<&'static str>,
    pub matched_count: usize,
    pub configs: Vec<DiscoveredConfig>,
}

pub async fn get_discovery() -> Json<DiscoveryResponse> {
    let roots = vec!["/etc", "/opt", "/srv", "/home", "/root"];
    let host_re = Regex::new(r"(?m)hostname:\s*([^\s#]+)").unwrap();
    let keys = ["ingress:", "tunnel:", "credentials-file:", "hostname:"];
    let mut configs = Vec::new();

    for root in &roots {
        if !Path::new(root).exists() {
            continue;
        }
        for entry in WalkDir::new(root)
            .max_depth(5)
            .into_iter()
            .filter_entry(|e| {
                let n = e.file_name().to_string_lossy();
                n != "node_modules" && n != ".git" && n != "target" && n != ".venv" && n != "venv"
            })
            .filter_map(|e| e.ok())
        {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            if ext != "yml" && ext != "yaml" && ext != "json" {
                continue;
            }
            let Ok(content) = fs::read_to_string(p) else {
                continue;
            };
            let matched: Vec<String> = keys
                .iter()
                .filter(|k| content.contains(*k))
                .map(|k| k.trim_end_matches(':').to_string())
                .collect();
            if matched.is_empty() {
                continue;
            }
            let hostnames: Vec<String> = host_re
                .captures_iter(&content)
                .map(|c| c[1].trim_matches('"').trim_matches(',').to_string())
                .collect();
            let mut hasher = Sha256::new();
            hasher.update(content.as_bytes());
            let hash = format!("{:x}", hasher.finalize());

            configs.push(DiscoveredConfig {
                path: p.display().to_string(),
                matched_keys: matched,
                hostnames,
                sha256_short: hash[..12].to_string(),
                secrets_redacted: true,
            });
            if configs.len() >= 100 {
                break;
            }
        }
    }

    Json(DiscoveryResponse {
        scanned_roots: roots,
        matched_count: configs.len(),
        configs,
    })
}
