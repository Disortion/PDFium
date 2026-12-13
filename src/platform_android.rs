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
//!   into our cache dir;
//! * pdfium (`libpdfium.so`) is loaded from the APK's own
//!   `applicationInfo.nativeLibraryDir`, exactly like the desktop loads it
//!   from beside the exe — no extractNativeLibs, no admin, no root.
use std::path::PathBuf;

use jni::objects::{JObject, JString};
use jni::sys::jobject;
use jni::{jni_sig, jni_str};

use crate::app;
use crate::core::library;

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

    // Tell the loader where the APK keeps its native libraries.
    library::set_android_native_dir(guess_native_library_dir(&app));

    // Fold the launch intent's PDF (if any) into our cache dir, where the
    // rest of the app treats it like a normal file.
    let start_file = cache_intent_pdf(&app);

    let mut options = app::native_options();
    options.android_app = Some(app);
    if let Err(err) = eframe::run_native(
        "PDFium",
        options,
        Box::new(move |cc| match app::bootstrap(start_file, cc) {
            Ok(a) => Ok(Box::new(a) as Box<dyn eframe::App>),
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

/// Copy the PDF referenced by the launch intent into our cache dir.
///
/// Android hands third-party apps `content://` URIs; those cannot be
/// `open`ed directly, so we stream them through the Java
/// ContentResolver (openInputStream → read loop → cache file). We do not
/// hold any reference open afterwards, so the document stays readable by
/// the render pool exactly like a desktop file.
fn cache_intent_pdf(app: &android_activity::AndroidApp) -> Option<PathBuf> {
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let activity = app.activity_as_ptr() as jobject;
    let dest = cache_dir(app)?;
    vm.attach_current_thread(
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
            let uri = env
                .call_method(
                    &intent,
                    jni_str!("getData"),
                    jni_sig!("()Landroid/net/Uri;"),
                    &[],
                )?
                .l()?;
            if uri.is_null() {
                return Ok(None); // plain launcher start, nothing to open
            }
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
                return Ok(None); // provider refused; fall back to the empty app
            }
            let buffered = env.new_object(
                jni_str!("java/io/BufferedInputStream"),
                jni_sig!("(Ljava/io/InputStream;I)V"),
                &[(&stream).into(), 65536i32.into()],
            )?;
            let buffer = env.byte_array_from_slice(&[0u8; 64 * 1024][..])?;
            let mut out: Vec<u8> = Vec::with_capacity(1 << 20);
            loop {
                let n: i32 = env
                    .call_method(
                        &buffered,
                        jni_str!("read"),
                        jni_sig!("([B)I"),
                        &[(&buffer).into()],
                    )?
                    .i()?;
                if n <= 0 {
                    break;
                }
                // JNI bytes are i8; PDF bytes are u8 — identical bit pattern.
                let mut chunk = vec![0i8; n as usize];
                buffer.get_region(env, 0, &mut chunk)?;
                let chunk: Vec<u8> = unsafe { std::mem::transmute(chunk) };
                out.extend_from_slice(&chunk);
                if out.len() > 256 * 1024 * 1024 {
                    return Err("intent PDF exceeds 256 MB".into());
                }
            }
            let _ = env.call_method(&buffered, jni_str!("close"), jni_sig!("()V"), &[]);
            if out.is_empty() {
                return Ok(None);
            }
            let name = format!(
                "intent-{}.pdf",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            );
            let path = dest.join(&name);
            std::fs::write(&path, &out)?;
            log::info!(
                "intent PDF cached at {} ({} KB)",
                path.display(),
                out.len() / 1024
            );
            Ok(Some(path))
        },
    )
    .ok()
    .flatten()
}

/// Writable cache dir (getCacheDir). external_data_path is the primary
/// because it survives the least permissions; internal as fallback.
fn cache_dir(app: &android_activity::AndroidApp) -> Option<PathBuf> {
    // Prefer the internal cache: no storage permission needed, ever.
    let internal = app
        .internal_data_path()
        .map(|p| p.join("cache"))
        .filter(|p| std::fs::create_dir_all(p).is_ok());
    if internal.is_some() {
        return internal;
    }
    app.external_data_path().map(|p| p.join("cache"))
}
