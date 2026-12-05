# Metadata policy

ImageBear is a local-first editor. Its exports currently contain the rendered image
pixels and, where the format supports it, the document ICC color profile.

## What is preserved

| Metadata | Import | Export |
| :--- | :--- | :--- |
| ICC color profile | Parsed and used for color conversion | Preserved for PNG, PSD, and RPSD outputs |
| XMP | Not used by the editor | Not copied |
| EXIF | Not used by the editor | Not copied |
| IPTC | Not used by the editor | Not copied |

The native RPSD project keeps ImageBear's document model, including the ICC
profile. It is the right format when a project must be reopened without losing
editor state.

If an exported file must retain copyright, keywords, camera data, or other
XMP/EXIF/IPTC fields, preserve those fields with a metadata-aware tool after
export, or keep the original source file alongside the ImageBear export.

## XMP identifiers

The image decoder recognizes standard XMP identifiers so it can read images that
contain XMP packets. These are protocol constants, not product branding:

- `XML:com.adobe.xmp`
- `http://ns.adobe.com/xap/1.0/`
- `http://ns.adobe.com/xmp/extension/`
- `adobe:ns:meta/`

The release branding check permits these exact identifiers and still rejects
product names used as branding. Removing or changing them would break XMP
interoperability, so ImageBear does not do that.

The decision record is in
[decisions/0001-xmp-identifiers.md](decisions/0001-xmp-identifiers.md).
