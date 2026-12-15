# Beep Android (Jetpack Compose)

Native Kotlin 2.1 + Jetpack Compose Material 3 phone app (`minSdk = 26`, `targetSdk = 35`) implementing Beep's Calm + Diri visual system on top of `crates/mobile-ffi` (`BeepMobileCore` via UniFFI).

## Visual and architectural rules

- **Calm achromatic ladders** (`theme/BeepTheme.kt`):
  - Dark: `#111111 -> #171717 -> #1F1F1F -> #262626`
  - Light: `#F4F4F5 -> #FAFAFA -> #FFFFFF -> #E9E9EC`
  - Semantic accents only: amber (`needsYou`), emerald (`ok`), and red (`err`).
- **Single-slot 14.dp status mark** (`components/StatusIndicator.kt`): `NEEDS_YOU > WORKING > FAILED > UNREAD > IDLE`.
- **Native rendering**: Compose Markdown prose (`multiplatform-markdown-renderer-m3`), declarative OpenUI blocks (`components/OpenUiRenderer.kt`), `android.graphics.pdf.PdfRenderer` pages (`PdfViewerSheet`), Filament `.glb`/`.gltf` viewport (`Model3dViewerSheet`), and a lazy `WebView` mounted only while `HtmlPreviewSheet` is open.

## Prerequisites

- JDK 17 or newer
- Android SDK Platform 35 (`ANDROID_HOME` set, or `sdk.dir=/path/to/Android/Sdk` in `apps/android/local.properties`)
- Android NDK (r26+) and `cargo-ndk` (`cargo install cargo-ndk`)
- Rust Android targets (`rustup target add aarch64-linux-android x86_64-linux-android`)

## Build steps

### 1. Build `beep-mobile-ffi` and generate UniFFI Kotlin bindings

From the repository root:

```bash
./scripts/android-ffi.sh
```

This compiles `libbeep_mobile_ffi.so` for `arm64-v8a` and `x86_64` into `apps/android/app/src/main/jniLibs/` and generates `uniffi.beep_mobile_ffi` under `apps/android/app/src/main/java/`.

`MainActivity` boots `UniFfiBeepBackend` automatically via `BeepBackendFactory.create(applicationContext)` when `libbeep_mobile_ffi.so` is bundled, and falls back to `PreviewBeepBackend` before `./scripts/android-ffi.sh` has run.

### 2. Assemble the debug APK

`PreviewBeepBackend` is enabled by default so UI previews and debug builds work even before running `./scripts/android-ffi.sh`:

```bash
cd apps/android
./gradlew assembleDebug
```

Output APK: `apps/android/app/build/outputs/apk/debug/app-debug.apk`.

### 3. Run JVM unit tests

```bash
cd apps/android
./gradlew testDebugUnitTest
```
