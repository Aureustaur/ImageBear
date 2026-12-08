# Releasing ImageBear

## Before tagging

1. Sync the workspace version in `Cargo.toml`, `Cargo.lock`, `README.md`, and
   `CHANGELOG.md`.
2. Add a categorized `CHANGELOG.md` section for the version. The release notes
   generator requires at least one change entry.
3. Run `cargo fmt --all -- --check` and `make gate`. The gate includes the
   branding check, the packaging icon contract, its packaged-archive regression
   cases, and the full offline test suite. The Release workflow also scans the
   built archives and validates the AppStream metadata before publishing.
4. Preview the generated notes locally with a downloaded or freshly built set of
   release assets.
5. Confirm the metadata policy in [METADATA.md](METADATA.md) is still accurate.

## Publishing

1. Commit the release on `main` with the repository owner as the author. Do not
   add generated-with attribution.
2. Create an annotated tag:
   `git tag -a vX.Y.Z -m "ImageBear vX.Y.Z"`.
3. Push `main` and the tag. Never move or delete a published tag.
4. Let the Release workflow run. The publish job creates a draft, attaches all
   assets, generates `release.json`, verifies the draft assets and checksums,
   and only then publishes the release.
5. Confirm the Release workflow and the follow-up release-page check pass.
6. Download the published assets and run the checks in
   [Release verification](#release-verification).

## Release verification

```sh
sha256sum -c SHA256SUMS.txt
gh attestation verify imagebear-linux-amd64.deb --repo Aureustaur/ImageBear
```

Repeat the attestation check for each platform asset. The Release workflow also
checks the published page structure, asset set, checksums, and provenance.

## Immutable releases

Repository setting: enable release immutability only after the draft-first
workflow has been exercised on a normal release. Immutability applies to future
releases, locks their tags and assets, and still allows editing the title, notes,
and Latest status. Draft-first is required so a partial upload is never locked.

## Engine releases

Engine tags use `editor-core-vX.Y.Z`. The engine workflow verifies the tag
version, runs the engine tests, packages the crate, publishes checksums, and
attests the crate. Keep the compatibility matrix and the release body aligned
with ImageBear, [InkBear](https://github.com/Aureustaur/InkBear), and
[CutBear](https://github.com/Aureustaur/CutBear) support.
