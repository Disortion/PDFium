//! Where PDFs live and whether we may read them.
//!
//! * Desktop: always allowed; start in the user's Downloads folder.
//! * Android: reading arbitrary files needs storage access. On Android 11+
//!   that is "All files access" (a Settings toggle); on Android 10 and below
//!   it is the Storage permission (granted from the app's Settings page).
//!   Both are granted in system Settings, so a pure-native app only needs to
//!   open the right page and poll — no `onActivityResult` (and so no Java).

use std::path::PathBuf;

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
