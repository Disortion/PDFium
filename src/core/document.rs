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

/// Collect page geometry + metadata from an open document handle.
fn gather(doc: &PdfDocument<'_>) -> (Vec<PageInfo>, DocMeta) {
    let pages: Vec<PageInfo> = doc
        .pages()
        .iter()
        .map(|page| PageInfo {
            width_pt: page.width().value,
            height_pt: page.height().value,
            rotation: match page.rotation() {
                Ok(PdfPageRenderRotation::Degrees90) => 90,
                Ok(PdfPageRenderRotation::Degrees180) => 180,
                Ok(PdfPageRenderRotation::Degrees270) => 270,
                _ => 0,
            },
        })
        .collect();
    let meta = DocMeta {
        title: doc
            .metadata()
            .get(PdfDocumentMetadataTagType::Title)
            .map(|t| t.value().to_string()),
        author: doc
            .metadata()
            .get(PdfDocumentMetadataTagType::Author)
            .map(|t| t.value().to_string()),
        subject: doc
            .metadata()
            .get(PdfDocumentMetadataTagType::Subject)
            .map(|t| t.value().to_string()),
        producer: doc
            .metadata()
            .get(PdfDocumentMetadataTagType::Producer)
            .map(|t| t.value().to_string()),
    };
    (pages, meta)
}
