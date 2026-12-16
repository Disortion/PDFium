//! An open document: page geometry + parsed metadata, as handed out by the
//! engine.
//!
//! The mupdf crate's `Document` handle is transient here: MuPDF contexts
//! are thread-local, so every function that needs engine data opens the
//! document on *its own* thread and copies out the cheap facts (geometry,
//! metadata). The app-side `Document` is plain data, safe to share across
//! threads with the render pool and the UI.
//!
//! MuPDF reports page bounds already rotated (the page's `/Rotate` is
//! baked into the page transform), so `PageInfo::rotation` comes out as 0
//! and width/height are the effective on-screen dimensions.

use std::path::{Path, PathBuf};

/// Cheap page facts needed by the layout engine; gathered once per load.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageInfo {
    /// Page width in PDF points (1/72 inch), after rotation.
    pub width_pt: f32,
    /// Page height in PDF points, after rotation.
    pub height_pt: f32,
    /// Page rotation in degrees (0/90/180/270) as authored in the PDF.
    ///
    /// Always 0 from MuPDF: `bounds()` already applies the page's own
    /// rotation flag, so width/height are the effective dimensions.
    pub rotation: u16,
}

impl PageInfo {
    /// Dimensions after applying the page's own rotation flag.
    pub fn rotated_size(&self) -> (f32, f32) {
        if self.rotation == 90 || self.rotation == 270 {
            (self.height_pt, self.width_pt)
        } else {
            (self.width_pt, self.height_pt)
        }
    }
}

/// Document-level metadata shown in the sidebar / title bar.
#[derive(Debug, Clone, Default)]
pub struct DocMeta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub producer: Option<String>,
}

pub struct Document {
    /// Path the file was opened from (None when loaded from bytes in tests).
    pub path: Option<PathBuf>,
    /// Page geometry cache.
    pub pages: Vec<PageInfo>,
    /// Parsed metadata.
    pub meta: DocMeta,
}

/// Open a MuPDF document from a path, portably.
///
/// The mupdf crate's `Document::open` takes a `FilePath`, which maps to
/// `str` on Windows and raw bytes on unix — and neither `Path` nor
/// `PathBuf` satisfy it on every platform. `to_string_lossy` covers both
/// (lossy only for non-UTF-8 unix filenames, which then simply fail to
/// open and surface as an ordinary engine error).
pub fn engine_open(path: &Path) -> Result<mupdf::Document, mupdf::Error> {
    mupdf::Document::open(&*path.to_string_lossy())
}

impl Document {
    /// Open a file, gathering page geometry + metadata up front.
    pub fn open(path: &Path) -> Result<Self, DocumentError> {
        let doc = engine_open(path).map_err(|source| DocumentError::Engine {
            file: Some(path.to_path_buf()),
            source,
        })?;
        let (pages, meta) = gather(&doc)?;
        Ok(Self {
            path: Some(path.to_path_buf()),
            pages,
            meta,
        })
    }

    /// Open from in-memory bytes (tests, embedded samples).
    pub fn open_bytes(bytes: &[u8]) -> Result<Self, DocumentError> {
        let doc = mupdf::Document::from_copied_bytes(bytes, "pdf")?;
        let (pages, meta) = gather(&doc)?;
        Ok(Self {
            path: None,
            pages,
            meta,
        })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// The most human-friendly name for this document.
    pub fn display_name(&self) -> String {
        match &self.path {
            Some(p) => p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "document".into()),
            None => self.meta.title.clone().unwrap_or_else(|| "untitled".into()),
        }
    }

    pub fn is_rtl_heavy(&self) -> bool {
        // Heuristic used by the UI to pick initial sidebar direction.
        self.pages
            .first()
            .map(|p| p.width_pt > p.height_pt)
            .unwrap_or(false)
    }

    /// A document whose every page is assumed to look like page 0. Exact for
    /// the overwhelming majority of files (slides, scans, books); the real
    /// geometry replaces it moments later via [`Document::with_pages`].
    pub fn provisional(
        path: Option<PathBuf>,
        count: usize,
        first: PageInfo,
        meta: DocMeta,
    ) -> Self {
        Self {
            path,
            pages: vec![first; count],
            meta,
        }
    }

    /// The same document with measured page geometry.
    pub fn with_pages(&self, pages: Vec<PageInfo>) -> Self {
        Self {
            path: self.path.clone(),
            pages,
            meta: self.meta.clone(),
        }
    }
}

#[derive(Debug)]
pub enum DocumentError {
    /// The engine refused the document (bad file, needs a password...).
    Engine {
        /// File it happened to, for a helpful message.
        file: Option<PathBuf>,
        source: mupdf::Error,
    },
}

impl DocumentError {
    /// True when the failure was a password-protected document.
    pub fn is_password(&self) -> bool {
        match self {
            DocumentError::Engine { source, .. } => {
                source.to_string().to_lowercase().contains("password")
            }
        }
    }
}

impl std::fmt::Display for DocumentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DocumentError::Engine { file, source } => match file {
                Some(path) => write!(f, "{}: {source}", path.display()),
                None => write!(f, "{source}"),
            },
        }
    }
}
impl std::error::Error for DocumentError {}

impl From<mupdf::Error> for DocumentError {
    fn from(source: mupdf::Error) -> Self {
        DocumentError::Engine { file: None, source }
    }
}

/// Geometry of one page.
fn page_info(page: &mupdf::Page) -> Result<PageInfo, mupdf::Error> {
    let bounds = page.bounds()?;
    Ok(PageInfo {
        width_pt: bounds.width().max(0.0),
        height_pt: bounds.height().max(0.0),
        rotation: 0,
    })
}

fn read_meta(doc: &mupdf::Document) -> DocMeta {
    let tag = |name: mupdf::MetadataName| -> Option<String> {
        match doc.metadata(name) {
            Ok(s) if !s.is_empty() => Some(s),
            _ => None,
        }
    };
    DocMeta {
        title: tag(mupdf::MetadataName::Title),
        author: tag(mupdf::MetadataName::Author),
        subject: tag(mupdf::MetadataName::Subject),
        producer: tag(mupdf::MetadataName::Producer),
    }
}

/// Everything needed to paint the first frame: page count, page 0 and the
/// metadata. Cheap (no per-page work) whatever the file size.
///
/// `Ok(None)` means the file has no pages; `Err` means the engine refused
/// even the first page (password, damaged xref, ...).
pub fn first_look(
    doc: &mupdf::Document,
) -> Result<Option<(usize, PageInfo, DocMeta)>, mupdf::Error> {
    let count = doc.page_count()? as usize;
    if count == 0 {
        return Ok(None);
    }
    let first = doc.load_page(0)?;
    Ok(Some((count, page_info(&first)?, read_meta(doc))))
}

/// Geometry of every page. This touches each page object, so on a book-sized
/// file it takes long enough that it must never run on the UI thread.
pub fn gather_page_infos(doc: &mupdf::Document) -> Result<Vec<PageInfo>, mupdf::Error> {
    let count = doc.page_count()? as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let page = doc.load_page(i as i32)?;
        out.push(page_info(&page)?);
    }
    Ok(out)
}

/// Collect page geometry + metadata from an open document handle.
fn gather(doc: &mupdf::Document) -> Result<(Vec<PageInfo>, DocMeta), mupdf::Error> {
    Ok((gather_page_infos(doc)?, read_meta(doc)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provisional_document_repeats_the_first_page() {
        let first = PageInfo {
            width_pt: 595.0,
            height_pt: 842.0,
            rotation: 0,
        };
        let doc = Document::provisional(None, 300, first, DocMeta::default());
        assert_eq!(doc.page_count(), 300);
        assert!(doc.pages.iter().all(|p| *p == first));
        let measured = vec![first; 3];
        assert_eq!(doc.with_pages(measured).page_count(), 3);
    }
}
