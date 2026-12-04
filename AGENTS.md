# Project Rules

## 1. No Emojis Policy

- Do not use emojis anywhere in this project.
- Applies to all UI elements, button labels, dialogs, toasts, documentation (README, CHANGELOG, SECURITY, GEMINI), commit messages, release descriptions, and tool outputs.
- Replace emojis with plain text labels, standard typography, or styling. The only exception is content that explicitly demonstrates an emoji as an example.

## 2. Build and Release Policy

- **Always compile and verify before a release.** Run `make gate` and `cargo fmt --all -- --check`, and confirm they pass cleanly. `make gate` runs Clippy with warnings denied and the full offline test suite.
- **Always sync versions and docs.** Bump semantic versions (`X.Y.Z`) consistently in the workspace `Cargo.toml`, `Cargo.lock`, `README.md`, and `CHANGELOG.md`. The About dialog reads the workspace version through `CARGO_PKG_VERSION`.
- **Preserve the engineering charter.** Follow `GEMINI.md`: pure Rust and permissive licenses only, no generative AI or network services, and a strict `editor-core` / `editor-app` separation.
- **Push and publish a written release page.** Commit the release on `main`, create an annotated tag (`git tag -a vX.Y.Z -m "PhotoBear vX.Y.Z"`), and push both `main` and the tag to `origin`. Never force-push or move an already published tag; advance to the next patch version for follow-up fixes.
- **Verify automation and assets.** Confirm the CI and Release workflows finish successfully, and inspect the GitHub Release page to confirm every platform archive was uploaded.
- **Release notes are structured and zero-emoji.** Use a clear title, a short summary, categorized changes, a verification note, an asset table with SHA-256 checksums, and a compare link.

## 3. Commit Attribution Policy

- All commits must use the repository owner's authorship only.
- Never add Codebuff as a co-author or contributor, and never include a "Generated with Codebuff" line, `Co-Authored-By: Codebuff`, or any similar generated-with attribution in a commit message.
