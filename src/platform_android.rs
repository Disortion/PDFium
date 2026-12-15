//! PDFium — Android entry point.
//!
//! One crate, every platform: the app core lives in `pdfium_viewer::app`;
//! here we only do what Android requires. The APK uses the framework's
//! `android.app.NativeActivity` (no Java code in the APK at all — see
//! docs/ANDROID.md), so the entry contract is:
//!
//! * the crate is built as a `cdylib` named `libpdfium_viewer.so`
//!   (meta-data `android.app.lib_name` = `pdfium_viewer` in the manifest);
//! * the framework dlsym's `ANativeActivity_onCreate` (provided by the
//!   `android-activity` crate), which spawns the main-loop thread that
//!   calls our `#[unsafe(no_mangle)] fn android_main(app: AndroidApp)`.
//!
//! Android specifics handled here:
//! * logging → logcat (`android_logger`);
//! * the ACTION_VIEW / ACTION_SEND intent that launched us: Android only
//!   lets a native app read content:// URIs through a Java
//!   `ContentResolver`, so we use a handful of JNI calls to stream the PDF
//!   into persistent app-private storage;
//! * pdfium (`libpdfium.so`) is loaded from the APK's own
//!   `applicationInfo.nativeLibraryDir`, exactly like the desktop loads it
//!   from beside the exe — no extractNativeLibs, no admin, no root.
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use jni::objects::{JObject, JString};
use jni::sys::jobject;
use jni::{jni_sig, jni_str};

use crate::app;
use crate::core::library;

/// Package id from the manifest; used for the Settings deep-link URI.
const PACKAGE: &str = "io.github.disortion.pdfium";

/// Active activities, newest last, so UI code can make JNI calls on demand.
/// NativeActivity creates another instance for each external PDF open.
static APP: OnceLock<Mutex<Vec<android_activity::AndroidApp>>> = OnceLock::new();

/// Called by the `android-activity` crate on the app's main-loop thread
/// each time an Activity instance is created.
#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("PDFium")
            .with_max_level(log::LevelFilter::Info),
    );
    log::info!("android_main: PDFium {} starting", crate::VERSION);

    // The release profile uses panic = "abort": the default hook prints
    // to stderr, which never reaches logcat, so a Rust panic looks like a
    // silent SIGABRT ("app keeps crashing" with nothing in the log). Route
    // panics through the logger so the message + location land in logcat
    // under the PDFium tag (and in the CI smoke dump) before the abort.
    std::panic::set_hook(Box::new(|info| {
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("unknown panic");
        match info.location() {
            Some(loc) => log::error!("PANIC {}:{}: {msg}", loc.file(), loc.line()),
            None => log::error!("PANIC: {msg}"),
        }
    }));

    let activity_ptr = app.activity_as_ptr();
    APP.get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap()
        .push(app.clone());

    // Tell the loader where the APK keeps its native libraries.
    library::set_android_native_dir(guess_native_library_dir(&app));

    // Persist settings (recents, theme) in the app's private storage:
    // NativeActivity sets no HOME, so the desktop per-user lookup has no
    // path to offer here.
    app::set_android_data_dir(imported_files_dir(&app));

    // Fold the launch intent's PDF (if any) into persistent app storage,
    // where the rest of the app treats it like a normal file.
    let (start_file, import_error) = match cache_intent_pdf(&app) {
        Ok(path) => (path, None),
        Err(error) => {
            log::error!("Could not import PDF from Android intent: {error}");
            (
                None,
                Some(format!("Could not open PDF from file app: {error}")),
            )
        }
    };

    let mut options = app::native_options();
    options.android_app = Some(app);
    let start_files = start_file.into_iter().collect::<Vec<PathBuf>>();
    if let Err(err) = eframe::run_native(
        "PDFium",
        options,
        Box::new(move |cc| match app::bootstrap(start_files, cc) {
            Ok(mut a) => {
                if let Some(error) = import_error {
                    a.set_status_message(error);
                }
                Ok(Box::new(a) as Box<dyn eframe::App>)
            }
            Err(e) => {
                // Never hard-exit on Android: the process may host other
                // components; show the reason instead.
                log::error!("engine bootstrap failed: {e}");
                Ok(Box::new(app::FatalApp {
                    message: e.to_string(),
                }) as Box<dyn eframe::App>)
            }
        }),
    ) {
        log::error!("eframe::run_native failed: {err}");
    }
    if let Some(activities) = APP.get() {
        activities
            .lock()
            .unwrap()
            .retain(|activity| activity.activity_as_ptr() != activity_ptr);
    }
}

/// `applicationInfo.nativeLibraryDir` of our package: where
/// `libpdfiumviewer.so` and `libpdfium.so` were installed by the APK.
/// android-activity does not expose it, so we ask the activity.
fn guess_native_library_dir(app: &android_activity::AndroidApp) -> Option<PathBuf> {
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    vm.attach_current_thread(|env| -> Result<String, jni::errors::Error> {
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        let activity = activity.as_ref();
        let info = env
            .call_method(
                activity,
                jni_str!("getApplicationInfo"),
                jni_sig!("()Landroid/content/pm/ApplicationInfo;"),
                &[],
            )?
            .l()?;
        let dir = env
            .get_field(
                &info,
                jni_str!("nativeLibraryDir"),
                jni_sig!("Ljava/lang/String;"),
            )?
            .l()?;
        let dir = unsafe { env.as_cast_raw::<JString>(&dir)? };
        Ok(dir.try_to_string(env)?.to_string())
    })
    .ok()
    .map(PathBuf::from)
    .filter(|p| !p.as_os_str().is_empty())
}

/// Copy the PDF referenced by the launch intent into persistent app storage.
///
/// Android usually hands third-party apps `content://` URIs; those cannot
/// be `open`ed directly, so we stream them through the Java ContentResolver
/// (openInputStream → read loop → private file). We do not hold any
/// reference open afterwards, so the document stays readable by the render
/// pool exactly like a desktop file.
fn cache_intent_pdf(app: &android_activity::AndroidApp) -> Result<Option<PathBuf>, String> {
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    let dest = imported_files_dir(app)
        .ok_or_else(|| "could not create persistent app storage".to_owned())?;
    let mut partial_path = None;
    let result = vm.attach_current_thread(
        |env| -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
            let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
            let activity = activity.as_ref();
            let intent = env
                .call_method(
                    activity,
                    jni_str!("getIntent"),
                    jni_sig!("()Landroid/content/Intent;"),
                    &[],
                )?
                .l()?;
            let action = env
                .call_method(
                    &intent,
                    jni_str!("getAction"),
                    jni_sig!("()Ljava/lang/String;"),
                    &[],
                )?
                .l()?;
            let action = if action.is_null() {
                String::new()
            } else {
                let action = unsafe { env.as_cast_raw::<JString>(&action)? };
                action.try_to_string(env)?.to_string()
            };
            let mut uri = env
                .call_method(
                    &intent,
                    jni_str!("getData"),
                    jni_sig!("()Landroid/net/Uri;"),
                    &[],
                )?
                .l()?;
            if uri.is_null() {
                // WhatsApp & co put the PDF in EXTRA_STREAM, not in the
                // intent data. It is usually a bare Uri, but some senders
                // wrap it in an ArrayList even for a single file — peel
                // the first element off whichever container arrived,
                // checking types instead of blind-casting to Uri.
                let extra_stream = env.new_string("android.intent.extra.STREAM")?;
                let stream = env
                    .call_method(
                        &intent,
                        jni_str!("getParcelableExtra"),
                        jni_sig!("(Ljava/lang/String;)Landroid/os/Parcelable;"),
                        &[(&extra_stream).into()],
                    )?
                    .l()?;
                if !stream.is_null() {
                    if env.is_instance_of(&stream, jni_str!("android/net/Uri"))? {
                        uri = stream;
                    } else if env.is_instance_of(&stream, jni_str!("java/util/List"))? {
                        let first = env
                            .call_method(
                                &stream,
                                jni_str!("get"),
                                jni_sig!("(I)Ljava/lang/Object;"),
                                &[0i32.into()],
                            )?
                            .l()?;
                        if !first.is_null() {
                            uri = first;
                        }
                    }
                }
            }
            if uri.is_null() {
                let clip = env
                    .call_method(
                        &intent,
                        jni_str!("getClipData"),
                        jni_sig!("()Landroid/content/ClipData;"),
                        &[],
                    )?
                    .l()?;
                if !clip.is_null() {
                    let item = env
                        .call_method(
                            &clip,
                            jni_str!("getItemAt"),
                            jni_sig!("(I)Landroid/content/ClipData$Item;"),
                            &[0i32.into()],
                        )?
                        .l()?;
                    if !item.is_null() {
                        uri = env
                            .call_method(
                                &item,
                                jni_str!("getUri"),
                                jni_sig!("()Landroid/net/Uri;"),
                                &[],
                            )?
                            .l()?;
                    }
                }
            }
            if uri.is_null() {
                if action == "android.intent.action.MAIN" || action.is_empty() {
                    return Ok(None);
                }
                return Err(format!("intent action {action} did not include a PDF URI").into());
            }
            log::info!("Importing Android PDF from intent action {action}");
            let resolver = env
                .call_method(
                    activity,
                    jni_str!("getContentResolver"),
                    jni_sig!("()Landroid/content/ContentResolver;"),
                    &[],
                )?
                .l()?;
            // resolver.openInputStream(uri) → InputStream
            let stream = env
                .call_method(
                    &resolver,
                    jni_str!("openInputStream"),
                    jni_sig!("(Landroid/net/Uri;)Ljava/io/InputStream;"),
                    &[(&uri).into()],
                )?
                .l()?;
            if stream.is_null() {
                return Err("the file provider returned no readable stream".into());
            }
            let buffered = env.new_object(
                jni_str!("java/io/BufferedInputStream"),
                jni_sig!("(Ljava/io/InputStream;I)V"),
                &[(&stream).into(), 65536i32.into()],
            )?;
            let buffer = env.byte_array_from_slice(&[0u8; 64 * 1024][..])?;
            // Unique per share (seconds), so the same file shared twice
            // keeps both copies and their annotation sidecars apart.
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let name = format!("shared-{stamp}.pdf");
            let path = dest.join(&name);
            partial_path = Some(path.clone());
            let mut out = std::fs::File::create(&path)?;
            let mut total_bytes = 0usize;
            loop {
                let n: i32 = env
                    .call_method(
                        &buffered,
                        jni_str!("read"),
                        jni_sig!("([B)I"),
                        &[(&buffer).into()],
                    )?
                    .i()?;
                if n < 0 {
                    break;
                }
                if n == 0 {
                    continue;
                }
                let mut chunk = vec![0i8; n as usize];
                buffer.get_region(env, 0, &mut chunk)?;
                let chunk: Vec<u8> = chunk.into_iter().map(|byte| byte as u8).collect();
                total_bytes += chunk.len();
                if total_bytes > 256 * 1024 * 1024 {
                    return Err("intent PDF exceeds 256 MB".into());
                }
                out.write_all(&chunk)?;
            }
            let _ = env.call_method(&buffered, jni_str!("close"), jni_sig!("()V"), &[]);
            if total_bytes == 0 {
                return Err("the file provider returned an empty file".into());
            }
            log::info!(
                "intent PDF copied to {} ({} KB)",
                path.display(),
                total_bytes / 1024
            );
            Ok(Some(path))
        },
    );
    match result {
        Ok(path) => Ok(path),
        Err(error) => {
            if let Some(path) = partial_path {
                let _ = std::fs::remove_file(path);
            }
            Err(error.to_string())
        }
    }
}

/// Persistent private storage for PDFs opened through Android intents.
fn imported_files_dir(app: &android_activity::AndroidApp) -> Option<PathBuf> {
    // Keep imported PDFs in persistent private storage so saved annotation
    // sidecars remain available when a document was shared into the app.
    let internal = app
        .internal_data_path()
        .map(|p| p.join("files"))
        .filter(|p| std::fs::create_dir_all(p).is_ok());
    if internal.is_some() {
        return internal;
    }
    app.external_data_path()
        .map(|p| p.join("files"))
        .filter(|p| std::fs::create_dir_all(p).is_ok())
}

/// Does the app currently have storage access?
///
/// * API 30+: "All files access" (`Environment.isExternalStorageManager`).
/// * API 29 and below: `READ_EXTERNAL_STORAGE` (legacy storage is enabled in
///   the manifest, so that permission alone exposes shared folders).
pub fn storage_access_granted() -> bool {
    let Some(app) = current_app() else {
        return false;
    };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    vm.attach_current_thread(|env| -> Result<bool, jni::errors::Error> {
        let sdk = env
            .get_static_field(
                jni_str!("android/os/Build$VERSION"),
                jni_str!("SDK_INT"),
                jni_sig!("I"),
            )?
            .i()?;
        if sdk >= 30 {
            return env
                .call_static_method(
                    jni_str!("android/os/Environment"),
                    jni_str!("isExternalStorageManager"),
                    jni_sig!("()Z"),
                    &[],
                )?
                .z();
        }
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        let activity = activity.as_ref();
        let perm = env.new_string("android.permission.READ_EXTERNAL_STORAGE")?;
        let r = env
            .call_method(
                activity,
                jni_str!("checkSelfPermission"),
                jni_sig!("(Ljava/lang/String;)I"),
                &[(&perm).into()],
            )?
            .i()?;
        Ok(r == 0)
    })
    .unwrap_or(false)
}

/// Open the Settings page where the user grants storage access: the
/// "All files access" page on Android 11+, else this app's details page
/// (which has the Storage permission toggle). The result is not delivered
/// back to us — callers poll [`storage_access_granted`].
pub fn request_storage_access() {
    let sdk = sdk_int().unwrap_or(0);
    if sdk >= 30 && start_settings("android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION") {
        return;
    }
    start_settings("android.settings.APPLICATION_DETAILS_SETTINGS");
}

fn sdk_int() -> Option<i32> {
    let app = current_app()?;
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    vm.attach_current_thread(|env| -> Result<i32, jni::errors::Error> {
        env.get_static_field(
            jni_str!("android/os/Build$VERSION"),
            jni_str!("SDK_INT"),
            jni_sig!("I"),
        )?
        .i()
    })
    .ok()
}

/// `startActivity(new Intent(action, Uri.parse("package:<ours>")))`.
fn start_settings(action: &str) -> bool {
    let Some(app) = current_app() else {
        return false;
    };
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    vm.attach_current_thread(|env| -> Result<(), jni::errors::Error> {
        let activity = unsafe { env.as_cast_raw::<JObject>(&activity)? };
        let activity = activity.as_ref();
        let action = env.new_string(action)?;
        let uri_text = env.new_string(format!("package:{PACKAGE}"))?;
        let uri = env
            .call_static_method(
                jni_str!("android/net/Uri"),
                jni_str!("parse"),
                jni_sig!("(Ljava/lang/String;)Landroid/net/Uri;"),
                &[(&uri_text).into()],
            )?
            .l()?;
        let intent = env.new_object(
            jni_str!("android/content/Intent"),
            jni_sig!("(Ljava/lang/String;Landroid/net/Uri;)V"),
            &[(&action).into(), (&uri).into()],
        )?;
        // FLAG_ACTIVITY_NEW_TASK
        env.call_method(
            &intent,
            jni_str!("addFlags"),
            jni_sig!("(I)Landroid/content/Intent;"),
            &[0x1000_0000i32.into()],
        )?;
        env.call_method(
            activity,
            jni_str!("startActivity"),
            jni_sig!("(Landroid/content/Intent;)V"),
            &[(&intent).into()],
        )?;
        Ok(())
    })
    .is_ok()
}

fn current_app() -> Option<android_activity::AndroidApp> {
    APP.get()
        .and_then(|activities| activities.lock().ok()?.last().cloned())
}
