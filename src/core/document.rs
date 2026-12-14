//! An open document: thin, mostly-lock-free wrapper over `pdfium_render`.
//!
//! `pdfium_render` handles are tied to a lifetime of the `Pdfium` instance.
//! Because we keep one `Pdfium` for the whole process, all `Document`
//! methods borrow the engine.

use std::path::{Path, PathBuf};

use pdfium_render::prelude::*;

use super::library::LoadError;

/// Cheap page facts needed by the layout engine; gathered once per load.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageInfo {
    /// Page width in PDF points (1/72 inch).
    pub width_pt: f32,
    /// Page height in PDF points.
    pub height_pt: f32,
    /// Page rotation in degrees (0/90/180/270) as authored in the PDF.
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

impl Document {
    /// Open a file, gathering page geometry + metadata up front.
    pub fn open(
        engine: &pdfium_render::prelude::Pdfium,
        path: &Path,
    ) -> Result<Self, DocumentError> {
        let doc = engine
            .load_pdf_from_file(path, None)
            .map_err(DocumentError::Pdfium)?;
        let (pages, meta) = gather(&doc);
        Ok(Self {
            path: Some(path.to_path_buf()),
            pages,
            meta,
        })
    }

    /// Open from in-memory bytes (tests, recent-files preview).
    pub fn open_bytes(
        engine: &pdfium_render::prelude::Pdfium,
        bytes: Vec<u8>,
    ) -> Result<Self, DocumentError> {
        let doc = engine
            .load_pdf_from_byte_vec(bytes, None)
            .map_err(DocumentError::Pdfium)?;
        let (pages, meta) = gather(&doc);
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
}

#[derive(Debug)]
pub enum DocumentError {
    Io(std::io::Error),
    Pdfium(PdfiumError),
    Engine(LoadError),
}

impl std::fmt::Display for DocumentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DocumentError::Io(e) => write!(f, "file error: {e}"),
            DocumentError::Pdfium(e) => write!(f, "pdf error: {e}"),
            DocumentError::Engine(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for DocumentError {}

impl From<LoadError> for DocumentError {
    fn from(e: LoadError) -> Self {
        DocumentError::Engine(e)
    }
}

/// Geometry of one page.
fn page_info(page: &PdfPage<'_>) -> PageInfo {
    PageInfo {
        width_pt: page.width().value,
        height_pt: page.height().value,
        rotation: match page.rotation() {
            Ok(PdfPageRenderRotation::Degrees90) => 90,
            Ok(PdfPageRenderRotation::Degrees180) => 180,
            Ok(PdfPageRenderRotation::Degrees270) => 270,
            _ => 0,
        },
    }
}

fn read_meta(doc: &PdfDocument<'_>) -> DocMeta {
    let tag = |t| doc.metadata().get(t).map(|v| v.value().to_string());
    DocMeta {
        title: tag(PdfDocumentMetadataTagType::Title),
        author: tag(PdfDocumentMetadataTagType::Author),
        subject: tag(PdfDocumentMetadataTagType::Subject),
        producer: tag(PdfDocumentMetadataTagType::Producer),
    }
}

/// Geometry of every page. This touches each page object, so on a book-sized
/// file it takes long enough that it must never run on the UI thread.
pub fn gather_page_infos(doc: &PdfDocument<'_>) -> Vec<PageInfo> {
    doc.pages().iter().map(|page| page_info(&page)).collect()
}

/// Everything needed to paint the first frame: page count, page 0 and the
/// metadata. Cheap (no per-page work) whatever the file size.
pub fn first_look(doc: &PdfDocument<'_>) -> Option<(usize, PageInfo, DocMeta)> {
    let count = doc.pages().len() as usize;
    if count == 0 {
        return None;
    }
    let first = doc.pages().get(0).ok()?;
    Some((count, page_info(&first), read_meta(doc)))
}

impl Document {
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

/// Collect page geometry + metadata from an open document handle.
fn gather(doc: &PdfDocument<'_>) -> (Vec<PageInfo>, DocMeta) {
    (gather_page_infos(doc), read_meta(doc))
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
