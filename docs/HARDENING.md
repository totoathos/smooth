# Smooth hardened fork — security changes

Base: upstream v0.7.1, commit 0b93af734ee2cc3ff02f89d10e24eb874bd22107.

## Changes

- Clipboard persistence fails closed: DPAPI errors are reported and no plaintext is written, even with SMOOTH_HOME. The asynchronous writer preserves a previous encrypted file on error. Legacy plaintext and user-exported pictures remain readable for compatibility; existing exported images and legacy history are not retroactively encrypted.
- Fresh configurations opt in to clipboard history, keyboard interception, screenshot offers, login-code detection, AI integrations and upstream release checks. Unpinned clipboard history has a one-day retention policy. Existing explicit settings are intentionally preserved; review them before using the fork.
- The secret detector checks multiple assignment lines, common connection-string components, URL userinfo and sensitive query parameters. Oversized text is not saved automatically. This is defense in depth, not a guarantee that every secret is recognized.
- Upstream release notices are optional and informational only. The in-process downloader, executable replacement, and handover command have been removed. Build this fork from reviewed source; do not install the upstream binary over it. Code signing requires a separately managed signing identity.
- The AI CLI integration no longer automatically discovers executable candidates. To enable it, set explicit absolute executable paths and SHA-256 pins using SMOOTH_CLAUDE_EXE / SMOOTH_CLAUDE_SHA256 and SMOOTH_CODEX_EXE / SMOOTH_CODEX_SHA256. Obtain the hashes from a trusted verified installation; a self-calculated hash alone does not establish provenance. Then enable the corresponding query in Settings. Update the pin only after verifying a new CLI release. The file is held open without write/delete sharing while it is verified and used. This is not a sandbox for third-party processes.
- The keyboard hook, local notifications, intentional picture exports, and explicit AI integration remain available where selected. DPAPI does not defend against all processes running as the same Windows user. The fork still uses the upstream installation/data locations; don't run both copies concurrently. Back up existing settings and review them before use.

## Verification

Run on Windows with Rust and Visual Studio C++ build tools:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked --keep-going
cargo test --workspace --locked
cargo build --release --locked -p smooth-shell
cargo audit
```

Test in an isolated VM with dummy clipboard data: turn clipboard history on, confirm files are DPAPI-sealed, check the one-day retention default, and ensure a failed seal leaves previous data untouched. Check that release notices only open the upstream page in a browser, not an executable. Test the CLI integration with absent, mismatched and correct pins.

This change set is a draft until Windows CI passes. It has not been compiled in the Linux workspace used to prepare it.
