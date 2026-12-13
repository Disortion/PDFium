# PDFium on Android

PDFium ships as one native Rust library on every platform, including
Android: the same `pdfium_viewer` crate, the same egui interface, the same
RTL/Arabic search. There is **no Java or Kotlin code in the APK** — the
entry point is the framework's `android.app.NativeActivity`, which the
`android-activity` crate bridges into our `android_main`.

Because there is no `classes.dex`, the manifest must declare
`android:hasCode="false"` — with the default (`true`) the package manager
rejects the install (`INSTALL_FAILED_INVALID_APK: code is missing`, shown
on-device as "App not installed as package appears to be invalid").

## How it fits together

```
APK (lib/arm64-v8a/)
├── libpdfium_viewer.so   ← the whole app (cdylib of the pdfium_viewer crate)
└── libpdfium.so          ← the PDF engine, loaded at runtime (never linked)
```

1. The launcher starts `android.app.NativeActivity` (see
   `android/app/src/main/AndroidManifest.xml`).
2. NativeActivity `dlsym`s `ANativeActivity_onCreate` — provided by the
   `android-activity` crate — which spawns the app's main-loop thread and
   calls our `#[unsafe(no_mangle)] fn android_main(app: AndroidApp)`
   (`src/platform_android.rs`).
3. `android_main`:
   - routes logging to logcat (`android_logger`, tag `PDFium`);
   - asks the Activity (three JNI calls, no Java of ours) where the APK's
     `nativeLibraryDir` is, so `core::library` can dlopen `libpdfium.so`
     from the package's own directory — exactly the "library beside the
     binary" model used on desktop;
   - if the app was launched from a file manager / share sheet, streams the
     PDF from its URI through the Java `ContentResolver` into persistent
     app-private storage, then opens it like a normal file;
   - streams the PDF directly to disk to avoid holding another full copy in
     memory. External opens use a new NativeActivity instance because the
     built-in NativeActivity does not expose `onNewIntent` to the Rust loop;
   - runs the same egui app as desktop via `eframe::run_native` with
     `NativeOptions.android_app`.
4. Everything after that is the platform-agnostic code in `src/app.rs`:
   toolbar, sidebar, tiles, gestures, ink, BiDi search.

## Building

You need: Rust (stable) with the Android targets, the Android SDK, an NDK
(any recent; CI uses 27.0), and Python 3.

```bash
rustup target add aarch64-linux-android
python3 scripts/setup_vendor.py android-arm64   # fetch libpdfium.so
python3 scripts/fetch_assets.py                 # fonts + launcher mipmaps
export ANDROID_HOME=/path/to/sdk
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/27.0.12077973
python3 scripts/make_apk.py                     # -> dist/PDFium-*.apk
```

`scripts/make_apk.py` runs the whole pipeline with stock SDK tools — no
Gradle, no AndroidX, no Java sources: `aapt2 compile+link`, `cargo build
--release`, `zipalign -f 4096` (16 KB page alignment, required on Android
15+), `apksigner`. Version code/name come from `Cargo.toml`. Without
`ANDROID_KEYSTORE` in the environment it signs with a generated local debug
keystore, so the first `make_apk.py` always succeeds; set the secret
(upload it to the repo as `ANDROID_KEYSTORE`/`ANDROID_KEYSTORE_PASS`) for
store-ready builds.

CI (`.github/workflows/android.yml`) checks both `aarch64` and `x86_64`
targets on every push and builds + signs the release APK on `v*` tags.

## Installing on a device

```bash
adb install dist/PDFium-1.0.0-android-aarch64-release.apk
```

Or open the APK on the device directly (allow "install unknown apps" for
your file manager once). The app registers for `application/pdf` VIEW and
SEND intents, so "Open with → PDFium" works from Drive, Chrome downloads,
and file managers.

## Design notes & constraints

- **NativeActivity, not GameActivity.** Zero Java in the APK is worth more
  to this project than GameActivity's input extras; the app already has its
  own gesture state machine (`ui/gestures.rs`) and egui provides the text
  layout. Trade-off: eframe cannot use AccessKit on
  `android-native-activity`, so screen-reader accessibility is not wired
  on Android (it works on desktop).
- **Soft keyboard.** winit's Android backend delivers key events (including
  the soft-keyboard's own letter keys) with `text` payloads, so the search
  box and page box accept typing. Composing IME input (long-hold accents,
  some third-party keyboards' suggestion strip) is not forwarded by winit
  0.30 as `Ime::Commit` on Android — plain typing works, exotic composing
  does not. This is the one known input limitation.
- **pdfium provenance.** `libpdfium.so` comes from
  [bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries)
  (same source as desktop, built against NDK r30, min API 23, and 16 KB
  page-aligned LOAD segments so the APK passes `zipalign -f 4096` and runs
  on Android 15+). It is loaded with `dlopen` from `nativeLibraryDir` at
  runtime; nothing links against it at build time, keeping the app updatable
  without root.
- **Storage.** PDFs opened via "Open with → PDFium" arrive as `content://`
  URIs and are streamed into persistent app-private storage (no permission).
  The in-app browser (toolbar → Open) lists real folders, which needs
  storage access: *All files access* on Android 11+, the *Storage*
  permission on Android 10 and below (`requestLegacyExternalStorage`).
  Both are granted on a Settings page the app opens for you
  (`platform_android::request_storage_access`); the browser polls until the
  grant lands, because a pure-native app has no `onActivityResult`. Note
  that Google Play restricts `MANAGE_EXTERNAL_STORAGE`; for a store release
  switch to the Storage Access Framework (needs a small Java helper).
- **Threading.** Same model as desktop: the UI thread only paints; tiles
  render on a worker pool (`core::render`); pdfium itself is called from
  Rust under the same one-handle-per-document discipline. `android_main`
  returns only when eframe's event loop does (activity destroy), and it
  never calls `std::process::exit` — that would subvert the Activity
  lifecycle.
- **Settings.** The same per-user `settings.json` model; on Android the
  `directories` crate resolves it under the app's external data dir, so
  theme/sidebar state survives relaunches and uninstalls keep data
  local to the app.
