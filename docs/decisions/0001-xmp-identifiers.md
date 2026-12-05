# 0001. Keep standard XMP identifiers and preserve the current metadata policy

- Status: Accepted
- Date: 2026-12-05

## Context

The 2.0.1 binaries contain standard XMP identifiers in their image-decoding
dependencies. They are not ImageBear branding and are not user-visible product
names. Removing the identifiers, or replacing the namespace URIs, would break
XMP interoperability. ImageBear itself does not read or write XMP today.

## Decision

1. Keep the standards-defined XMP identifiers used by the image stack:
   `XML:com.adobe.xmp`, `http://ns.adobe.com/xap/1.0/`,
   `http://ns.adobe.com/xmp/extension/`, and `adobe:ns:meta/`.
2. Do not spend a release on literal removal. A literal-removal release would
   have to drop XMP handling or obfuscate protocol bytes; neither is a safe
   improvement.
3. The branding release gate permits those exact identifiers and rejects
   inherited editor product names used as branding.
4. ImageBear does not currently preserve XMP, EXIF, or IPTC metadata. That
   limitation is documented in [../METADATA.md](../METADATA.md) and shown in the
   export dialog. ICC profiles are preserved where the format supports them.

## Consequences

- Users who need metadata preserved must use a metadata-aware tool or keep the
  source file. This is a documented limitation, not silent behavior.
- If metadata preservation is added later, it should use the standard XMP
  identifiers above and preserve ICC/EXIF/IPTC according to the metadata policy.
- A future upstream change could make metadata parsing optional. A request to the
  image-decoding projects is preferable to vendoring a fork solely to remove
  protocol constants.

## Upstream request draft

Proposal for the `image`/`zune-jpeg` maintainers: provide a compile-time feature
or decoder option that allows callers to skip XMP parsing while retaining ICC,
EXIF, and JPEG APP14 handling. Applications that do not consume XMP could then
avoid compiling XMP protocol identifiers without forking the decoder. ImageBear
does not need this immediately and will not vendor a fork for it.
