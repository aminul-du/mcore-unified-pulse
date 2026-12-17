# Contributing to MCore Unified Pulse

1. Run `cargo check`, `cargo build --release`, and `./scripts/run-audit.sh` before committing.
2. Never commit `.env*`, `*.bak`, `*.log`, tunnel credentials, or `audit/cutover/`.
3. Keep the UI vendor-native (zero external CDNs).
