//! In-process image clipboard payloads for layer pixels and Paste Into/Outside.

/// Tightly packed RGBA8 pixels copied from a document, anchored at a document-space origin.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageClipboard {
    pub name: String,
    pub origin_x: i32,
    pub origin_y: i32,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// Document dimensions the payload was copied from. A paste into a document with different
    /// dimensions is centered instead of using the old document-space origin. Zero means the
    /// source document is unknown, in which case the original origin is preserved.
    pub source_width: u32,
    pub source_height: u32,
}

impl ImageClipboard {
    pub fn new(
        name: impl Into<String>,
        origin_x: i32,
        origin_y: i32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> Option<Self> {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return None;
        }
        Some(Self {
            name: name.into(),
            origin_x,
            origin_y,
            width,
            height,
            rgba,
            source_width: 0,
            source_height: 0,
        })
    }

    /// Records which document the payload came from so same-document pastes can preserve the
    /// original location while cross-document pastes are centered.
    pub fn with_source_document(mut self, width: u32, height: u32) -> Self {
        self.source_width = width;
        self.source_height = height;
        self
    }

    /// Builds a payload centered in a document, used when pasting an external image.
    pub fn centered(
        name: impl Into<String>,
        doc_w: u32,
        doc_h: u32,
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    ) -> Option<Self> {
        Self::new(
            name,
            (doc_w as i32 - width as i32) / 2,
            (doc_h as i32 - height as i32) / 2,
            width,
            height,
            rgba,
        )
        .map(|payload| payload.with_source_document(doc_w, doc_h))
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

/// How pasted pixels interact with the current selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteMode {
    Normal,
    Into,
    Outside,
}
