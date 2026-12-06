# Security Policy

## Supported Versions

Only the latest release receives security patches.

| Version | Supported |
| ------- | --------- |
| 2.0.x   | Yes       |
| < 2.0   | No        |

## Reporting a Vulnerability

If you discover a security vulnerability or bypass in ImageBear, do not open a public issue.

Report vulnerabilities privately via [GitHub Security Advisories](https://github.com/morganlowe/ImageBear/security/advisories/new).

### High-Priority Surfaces

ImageBear parses complex local files and writes documents back to disk. We prioritize reports affecting:

- **File parsers**: memory exhaustion, out-of-bounds reads, integer overflow, decompression bombs, or denial of service in the PSD, RPSD, SVG, PNG, JPEG, WebP, GIF, TIFF, BMP, TGA, ICO, and PDF paths.
- **Archive handling**: path traversal, symlink escapes, or unsafe extraction from RPSD ZIP packages and compressed PSD data.
- **Atomic saves and recovery**: races, partial writes, snapshot path traversal, or recovery data overwriting a saved document.
- **CLI boundaries**: unsafe path handling, unexpected overwrites, or file writes outside the requested output path.
- **Resource limits**: unbounded layer, path, glyph, frame, or tile allocation triggered by a crafted document.

ImageBear has no account system, telemetry, or cloud API. Its only network request is an opt-in update check that asks GitHub for the latest release tag and sends nothing about the document. Reports about remote services should show how that request can be made to act on a document.

### Triage Expectations

- Submissions will be acknowledged and triaged as quickly as possible.
- Verified fixes will be published with a release tag and a security advisory before details are made public.
- Please include the affected version, platform, a minimal reproducer, and any relevant crash output or file sample.
