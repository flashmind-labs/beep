# Beep iOS (Native SwiftUI)

Native Swift 6 + SwiftUI iOS 17+ phone client for Beep, built on the Calm + Diri visual system and backed by `crates/mobile-ffi` (`BeepMobileCore` via UniFFI).

## Prerequisites

- macOS with Xcode 16+ and iOS 17+ SDK
- [XcodeGen](https://github.com/yonaskolb/XcodeGen) (`brew install xcodegen`)
- Rust toolchain with Apple iOS targets (only required for live `BeepCore.xcframework` builds):

```bash
rustup target add aarch64-apple-ios aarch64-apple-ios-sim x86_64-apple-ios
```

## Quick Preview Build (No Rust FFI Required)

`CoreBridge.swift` includes an interactive `PreviewBeepBackend` fallback when `Frameworks/BeepCore.xcframework` is not present. You can generate and run the Xcode project immediately:

```bash
cd apps/ios
xcodegen generate
open Beep.xcodeproj
```

Or build from the command line for the iOS Simulator:

```bash
xcodebuild \
  -project apps/ios/Beep.xcodeproj \
  -scheme Beep \
  -destination 'platform=iOS Simulator,name=iPhone 16' \
  CODE_SIGNING_ALLOWED=NO \
  build
```

## Full Build with `BeepCore.xcframework` (UniFFI)

1. Build the Rust static libraries, Swift bindings (`apps/ios/Generated/`), and `apps/ios/Frameworks/BeepCore.xcframework` from the repository root:

```bash
./scripts/ios-ffi.sh
```

2. Regenerate `Beep.xcodeproj` so XcodeGen picks up `Generated` and links `Frameworks/BeepCore.xcframework`:

```bash
cd apps/ios
xcodegen generate
```

3. Build and run on Simulator or a registered iPhone:

```bash
xcodebuild \
  -project apps/ios/Beep.xcodeproj \
  -scheme Beep \
  -destination 'platform=iOS Simulator,name=iPhone 16' \
  build
```

## Layout

- `project.yml`: XcodeGen specification for `Beep` (`com.flashmind.beep`) and `BeepLiveActivityExtension` (`com.flashmind.beep.live-activity`).
- `Sources/Theme/BeepTheme.swift`: Calm + Diri adaptive dark/light surface ladder and SF Pro / SF Mono typography tokens.
- `Sources/Core/`: `CoreBridge.swift` (`BeepCoreBackend`, `LiveBeepCoreBackend`, `PreviewBeepBackend`), `BeepStore.swift`, and `Haptics.swift`.
- `Sources/Components/`: `StatusIndicator.swift`, `OpenUIView.swift`, `DiffSheet.swift`, `Viewers.swift` (`PDFKitView`, `Model3DPreviewView`, lazy `HtmlPreviewSheet`), `QrPairingSheet.swift`, and `AgentLiveActivity.swift`.
- `Sources/Screens/`: `RootTabView.swift`, `HomeView.swift`, `ProjectsView.swift`, `SessionChatView.swift`, `MachinesView.swift`, and `SettingsView.swift`.
- `Sources/LiveActivityExtension/`: `BeepLiveActivityBundle.swift` WidgetKit bundle for Lock Screen and Dynamic Island Live Activities.
