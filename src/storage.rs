//! Where PDFs live and whether we may read them.
//!
//! * Desktop: always allowed; start in the user's Downloads folder.
//! * Android: reading arbitrary files needs storage access. On Android 11+
//!   that is "All files access" (a Settings toggle); on Android 10 and below
//!   it is the Storage permission (granted from the app's Settings page).
//!   Both are granted in system Settings, so a pure-native app only needs to
//!   open the right page and poll — no `onActivityResult` (and so no Java).

use std::path::PathBuf;

use crate::ui::gestures::InkStroke;

#[derive(serde::Serialize, serde::Deserialize)]
struct AnnotationFile {
    version: u8,
    strokes: Vec<StoredStroke>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct StoredStroke {
    points: Vec<StoredPoint>,
    color: [u8; 4],
    width: f32,
    /// Older sidecars have none; they load as plain ink.
    #[serde(default)]
    anchors: Vec<[f32; 2]>,
    /// Snap-highlighter bars (document space x0, y0, x1, y1). Older
    /// sidecars have none; they load as plain ink.
    #[serde(default)]
    rects: Vec<[f32; 4]>,
}

/// An ink stroke ready for the sidecar (annotation or whiteboard) file.
pub(crate) fn to_stored(stroke: &InkStroke) -> StoredStroke {
    StoredStroke {
        points: stroke
            .points
            .iter()
            .map(|(p, pressure)| StoredPoint {
                x: p.x,
                y: p.y,
                pressure: *pressure,
            })
            .collect(),
        color: stroke.color.to_array(),
        width: stroke.width,
        anchors: stroke.anchors.iter().map(|a| [a.x, a.y]).collect(),
        rects: stroke
            .rects
            .iter()
            .map(|r| [r.left(), r.top(), r.right(), r.bottom()])
            .collect(),
    }
}

/// A stored stroke back into live ink (annotation or whiteboard).
pub(crate) fn from_stored(stroke: StoredStroke) -> InkStroke {
    InkStroke {
        points: stroke
            .points
            .into_iter()
            .map(|p| (egui::Pos2::new(p.x, p.y), p.pressure.clamp(0.0, 1.0)))
            .collect(),
        // Saved with `Color32::to_array`, which is premultiplied; reading
        // it back as unmultiplied would darken translucent strokes
        // (highlighters) a little more on every save and reload.
        color: egui::Color32::from_rgba_premultiplied(
            stroke.color[0],
            stroke.color[1],
            stroke.color[2],
            stroke.color[3],
        ),
        width: stroke.width.max(0.1),
        anchors: stroke
            .anchors
            .into_iter()
            .map(|a| egui::Pos2::new(a[0], a[1]))
            .collect(),
        rects: stroke.rects.iter().copied().map(stored_rect).collect(),
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredPoint {
    x: f32,
    y: f32,
    pressure: f32,
}

fn annotation_path(pdf: &std::path::Path) -> PathBuf {
    pdf.with_extension("butterpdf.json")
}

/// Pre-rename sidecar (PDFium era): read once as a fallback so a rename of
/// the app never costs anyone their saved drawings.
fn legacy_annotation_path(pdf: &std::path::Path) -> PathBuf {
    pdf.with_extension("pdfium.json")
}

/// A stored `[x0, y0, x1, y1]` bar back into a document-space rect.
fn stored_rect(r: [f32; 4]) -> egui::Rect {
    egui::Rect::from_min_max(egui::Pos2::new(r[0], r[1]), egui::Pos2::new(r[2], r[3]))
}

/// Load the local annotation sidecar for a PDF. A missing sidecar means the
/// document has no saved annotations. Falls back to the pre-rename
/// `.pdfium.json` sidecar when the new one is absent, so drawings saved by
/// earlier versions keep loading.
pub fn load_annotations(pdf: &std::path::Path) -> std::io::Result<Vec<InkStroke>> {
    let mut sidecar = annotation_path(pdf);
    if !sidecar.is_file() && legacy_annotation_path(pdf).is_file() {
        sidecar = legacy_annotation_path(pdf);
    }
    let bytes = match std::fs::read(sidecar) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let file: AnnotationFile = serde_json::from_slice(&bytes).map_err(std::io::Error::other)?;
    if file.version != 1 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("unsupported annotation sidecar version {}", file.version),
        ));
    }
    Ok(file.strokes.into_iter().map(from_stored).collect())
}

/// Save page-space annotations alongside their source PDF.
pub fn save_annotations(pdf: &std::path::Path, strokes: &[InkStroke]) -> std::io::Result<()> {
    let file = AnnotationFile {
        version: 1,
        strokes: strokes.iter().map(to_stored).collect(),
    };
    let sidecar = annotation_path(pdf);
    let temporary = sidecar.with_extension("butterpdf.json.tmp");
    let bytes = serde_json::to_vec(&file).map_err(std::io::Error::other)?;
    std::fs::write(&temporary, bytes)?;
    if sidecar.exists() {
        let backup = sidecar.with_extension("butterpdf.json.bak");
        if backup.exists() {
            std::fs::remove_file(&backup)?;
        }
        if let Err(e) = std::fs::rename(&sidecar, &backup) {
            let _ = std::fs::remove_file(&temporary);
            return Err(e);
        }
        if let Err(e) = std::fs::rename(&temporary, &sidecar) {
            let _ = std::fs::remove_file(&temporary);
            return match std::fs::rename(&backup, &sidecar) {
                Ok(()) => Err(e),
                Err(restore) => Err(std::io::Error::other(format!(
                    "could not save annotations ({e}) or restore previous annotations ({restore})"
                ))),
            };
        }
        std::fs::remove_file(backup)?;
    } else if let Err(e) = std::fs::rename(&temporary, &sidecar) {
        let _ = std::fs::remove_file(&temporary);
        return Err(e);
    }
    Ok(())
}

/// `true` when the app may list and read shared storage.
pub fn has_access() -> bool {
    #[cfg(target_os = "android")]
    {
        crate::platform_android::storage_access_granted()
    }
    #[cfg(not(target_os = "android"))]
    {
        true
    }
}

/// Open the system Settings page where the user grants storage access.
/// Returns immediately; poll [`has_access`] to notice the grant.
pub fn request_access() {
    #[cfg(target_os = "android")]
    crate::platform_android::request_storage_access();
}

#[cfg(target_os = "android")]
const ANDROID_ROOT: &str = "/storage/emulated/0";

/// Folder the picker opens in the first time.
pub fn start_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        PathBuf::from(ANDROID_ROOT).join("Download")
    }
    #[cfg(not(target_os = "android"))]
    {
        directories::UserDirs::new()
            .and_then(|d| d.download_dir().map(|p| p.to_path_buf()))
            .or_else(|| directories::UserDirs::new().map(|d| d.home_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("/"))
    }
}

/// Where the "All PDFs" scan starts: all of shared storage on Android, the
/// user's home folder elsewhere.
pub fn scan_roots() -> Vec<PathBuf> {
    #[cfg(target_os = "android")]
    {
        vec![PathBuf::from(ANDROID_ROOT)]
    }
    #[cfg(not(target_os = "android"))]
    {
        directories::UserDirs::new()
            .map(|d| vec![d.home_dir().to_path_buf()])
            .unwrap_or_default()
    }
}

/// Folders the "All PDFs" scan never enters (app-private or huge).
pub fn scan_skip() -> Vec<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let root = PathBuf::from(ANDROID_ROOT);
        vec![root.join("Android/data"), root.join("Android/obb")]
    }
    #[cfg(not(target_os = "android"))]
    {
        let mut v = Vec::new();
        if let Some(d) = directories::UserDirs::new() {
            let home = d.home_dir().to_path_buf();
            for n in [
                "AppData",
                "Library",
                "node_modules",
                ".cargo",
                "target",
                "snap",
            ] {
                v.push(home.join(n));
            }
        }
        v
    }
}

/// Quick-jump locations shown above the file list.
pub fn shortcuts() -> Vec<(String, PathBuf)> {
    #[cfg(target_os = "android")]
    {
        let root = PathBuf::from(ANDROID_ROOT);
        vec![
            ("Downloads".to_owned(), root.join("Download")),
            ("Documents".to_owned(), root.join("Documents")),
            ("Internal storage".to_owned(), root),
        ]
    }

    #[cfg(not(target_os = "android"))]
    {
        let mut v = Vec::new();
        if let Some(d) = directories::UserDirs::new() {
            if let Some(p) = d.download_dir() {
                v.push(("Downloads".to_owned(), p.to_path_buf()));
            }
            if let Some(p) = d.document_dir() {
                v.push(("Documents".to_owned(), p.to_path_buf()));
            }
            v.push(("Home".to_owned(), d.home_dir().to_path_buf()));
        }
        v.retain(|(_, p)| p.is_dir());
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotation_sidecar_round_trips_strokes() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("sample.pdf");
        let expected = vec![InkStroke {
            points: vec![(egui::Pos2::new(12.5, 40.0), 0.7)],
            color: egui::Color32::from_rgba_unmultiplied(23, 45, 67, 89),
            width: 2.25,
            anchors: vec![egui::Pos2::new(1.0, 2.0), egui::Pos2::new(3.5, 4.5)],
            rects: vec![egui::Rect::from_min_max(
                egui::Pos2::new(10.0, 20.0),
                egui::Pos2::new(300.0, 28.0),
            )],
        }];

        save_annotations(&pdf, &expected).unwrap();
        save_annotations(&pdf, &expected).unwrap();
        let actual = load_annotations(&pdf).unwrap();
        assert_eq!(actual[0].points[0], expected[0].points[0]);
        assert_eq!(actual[0].color, expected[0].color);
        assert_eq!(actual[0].width, expected[0].width);
        assert_eq!(actual[0].anchors, expected[0].anchors);
        assert_eq!(actual[0].rects, expected[0].rects);
    }
}

/// A cheap identity for a PDF that survives moving and renaming: its size
/// plus an FNV-1a hash of the first and last 64 KiB. Used to remember where
/// a document was left. `None` if the file cannot be read.
pub fn fingerprint(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    const CHUNK: u64 = 64 * 1024;
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    let mut head = vec![0u8; CHUNK.min(len) as usize];
    file.read_exact(&mut head).ok()?;
    feed(&head);
    if len > CHUNK {
        let tail_len = CHUNK.min(len - CHUNK);
        file.seek(SeekFrom::Start(len - tail_len)).ok()?;
        let mut tail = vec![0u8; tail_len as usize];
        file.read_exact(&mut tail).ok()?;
        feed(&tail);
    }
    Some(format!("fp:{len:x}-{hash:016x}"))
}

#[cfg(test)]
mod fingerprint_tests {
    use super::fingerprint;

    #[test]
    fn same_content_same_fingerprint_even_after_a_move() {
        let dir = std::env::temp_dir().join(format!("butterpdf-fp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.pdf");
        let b = dir.join("renamed.pdf");
        let c = dir.join("other.pdf");
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&a, &body).unwrap();
        std::fs::write(&c, &body[..199_000]).unwrap();
        let fa = fingerprint(&a).unwrap();
        std::fs::rename(&a, &b).unwrap();
        assert_eq!(fingerprint(&b), Some(fa.clone()));
        assert_ne!(fingerprint(&c), Some(fa));
        assert!(fingerprint(&dir.join("missing.pdf")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
