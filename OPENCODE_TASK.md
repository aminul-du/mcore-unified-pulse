Build the Phase 1 MCore Unified Pulse Rust/Axum app inside /srv/mcore/mcore-unified-pulse/ now.
RULES:
1. DO NOT overwrite existing docs/, deploy/, .github/, or scripts/. DO NOT touch PID 554 (:18090), PID 545 (:18089), or /home/mcoreai/.cloudflared/config.yml.
2. Bind strictly to shadow port 127.0.0.1:18091 (configurable via PULSE_BIND env var). Read http://127.0.0.1:18090/ strictly READ-ONLY as legacy upstream.
3. Write Cargo.toml (axum, tokio, serde, serde_json, reqwest with rustls-tls, walkdir, regex, sha2, chrono, futures) and src/main.rs with:
   - Embedded 2026 Q4 vendor-native light-mode HTML/CSS/JS UI (zero external CDNs).
   - Interactive Track Isolation Toolbar & Live Search (Track 0 Browser Edge, Track 1 Local/Portable, Track 2 Control & MCP, Track 3 Audio Arena, Track 4 Cloud Accelerators, AIGov Policy).
   - Concurrent non-blocking probes (1500ms timeout) for :5176, :5177, :8000, :8100, :18089, :18090.
   - Read-only recursive scanner across /root, /home, /etc, /opt, /srv for .yml/.yaml/.json containing ingress:, tunnel:, credentials-file:, or hostname: (mask all secret values before returning JSON).
   - Endpoints: GET /, GET /health, GET /api/overview, GET /api/discovery, GET /api/evidence.
4. Run `cargo check` and `cargo build --release`, then stop and report the summary. Do NOT push to Git or modify Cloudflare DNS/tunnels.
