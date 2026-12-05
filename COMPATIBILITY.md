# Compatibility

ImageBear, [InkBear](https://github.com/morganlowe/InkBear), and
[CutBear](https://github.com/morganlowe/CutBear) share the `editor-core` document
engine. The engine is versioned separately from the applications so application
releases do not silently change document behavior.

## Engine contract

- `editor-core` releases use annotated tags named `editor-core-vX.Y.Z`.
- The engine crate package is `imagebear-editor-core`; the library name remains
  `editor_core`.
- ImageBear application releases use `vX.Y.Z`.
- CutBear pins one engine tag in its workspace `Cargo.toml`.
- Moving an engine tag is never allowed. Fixes ship as a new engine tag.
- A CutBear release must pass the compatibility fixture suite against the
  engine tag it pins.

## Release matrix

<!-- legacy names:start -->
Releases through 1.2.2 were published as PhotoBear.
<!-- legacy names:end -->

| CutBear | `editor-core` | ImageBear | Notes |
| :--- | :--- | :--- | :--- |
| 0.1.0 | `v1.1.0` | 1.1.0 | Initial split; the 1.1.0 release bundled both apps |
| 0.1.2 | `editor-core-v1.2.2` | 1.2.2 | First published split release; shared fixture suite |
| - | `editor-core-v2.0.0` | 2.0.0 | ImageBear rebrand; CutBear remains on 1.2.2 until its next update |

InkBear currently builds against the sibling `../ImageBear/crates/editor-core`
checkout rather than pinning an engine tag. Add an InkBear row when it pins a
released engine tag.

<!-- legacy names:start -->
`editor-core-v1.2.1` was published as an engine contract, but no PhotoBear 1.2.1
or CutBear 0.1.1 desktop archive was published. Versions 1.2.2 and 0.1.2
supersede them with identical engine code.
<!-- legacy names:end -->

## Fixtures

`compatibility/fixtures` is mirrored in both repositories. The suite contains
the same SVG, PDF, DXF, PSD, and RPSD artwork. `SHA256SUMS` verifies that both
copies stay byte-identical.

The fixture contract covers:

- SVG paths, holes, and fill rules.
- PDF path operators and coordinate transforms.
- DXF line, circle, arc, and polyline entities.
- Layered PSD and RPSD documents written by `editor-core`.
- Vector and raster layers that CutBear can turn into cut paths.

When a fixture changes, update both repositories in the same release cycle and
record the change in both changelogs.

## Verifying a download

Each release publishes per-asset `SHA256SUMS-*.txt` manifests and, from 1.2.2
and 0.1.2 onward, a combined `SHA256SUMS.txt`. Verify an archive with:

```bash
sha256sum -c SHA256SUMS.txt
```

Release archives from 1.2.2 and 0.1.2 onward also have GitHub build provenance.
Verify an archive with:

```bash
gh attestation verify imagebear-linux-x86_64.tar.gz --repo morganlowe/ImageBear
gh attestation verify cutbear-linux-x86_64.tar.gz --repo morganlowe/CutBear
```

## Updating CutBear's engine

1. Confirm the new `editor-core-vX.Y.Z` tag exists and its source checks pass.
2. Change the tag and package name in CutBear's workspace `Cargo.toml`.
3. Run `cargo update -p imagebear-editor-core` if Cargo has not refreshed the
   git source, then run `cargo fmt --all -- --check` and `make gate`.
4. Run the compatibility fixture tests.
5. Record the new row in the release matrix and in `CHANGELOG.md`.
