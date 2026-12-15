import PDFKit
import QuickLook
import RealityKit
import SwiftUI
import WebKit

// MARK: - Native PDFKit Viewer

/// Native `PDFView` wrapper for viewing session PDF artifacts without WebKit overhead.
public struct PDFKitView: UIViewRepresentable {
    public enum Source: Sendable, Equatable {
        case url(URL)
        case data(Data)
    }

    private let source: Source

    public init(url: URL) {
        self.source = .url(url)
    }

    public init(data: Data) {
        self.source = .data(data)
    }

    public func makeUIView(context: Context) -> PDFView {
        let pdfView = PDFView()
        pdfView.autoScales = true
        pdfView.displayMode = .singlePageContinuous
        pdfView.displayDirection = .vertical
        pdfView.backgroundColor = .clear
        applyDocument(to: pdfView)
        return pdfView
    }

    public func updateUIView(_ pdfView: PDFView, context: Context) {
        applyDocument(to: pdfView)
    }

    private func applyDocument(to pdfView: PDFView) {
        switch source {
        case let .url(url):
            if pdfView.document?.documentURL != url {
                pdfView.document = PDFDocument(url: url)
            }
        case let .data(data):
            if pdfView.document == nil {
                pdfView.document = PDFDocument(data: data)
            }
        }
    }
}

// MARK: - Native 3D Model Viewer (QuickLook + RealityKit)

/// Native 3D model inspector backed by QuickLook (`QLPreviewController`) for USDZ/OBJ files
/// and an inline `RealityKit` viewport fallback when no external file URL is provided.
public struct Model3DPreviewView: View {
    private let fileURL: URL?
    private let title: String

    public init(fileURL: URL?, title: String = "3D Artifact") {
        self.fileURL = fileURL
        self.title = title
    }

    public var body: some View {
        if let fileURL, QLPreviewController.canPreview(fileURL as NSURL) {
            QuickLookRepresentable(url: fileURL)
                .ignoresSafeArea(edges: .bottom)
        } else {
            RealityProceduralPreview(title: title, fileURL: fileURL)
        }
    }
}

private struct QuickLookRepresentable: UIViewControllerRepresentable {
    let url: URL

    func makeCoordinator() -> Coordinator {
        Coordinator(url: url)
    }

    func makeUIViewController(context: Context) -> QLPreviewController {
        let controller = QLPreviewController()
        controller.dataSource = context.coordinator
        return controller
    }

    func updateUIViewController(_ controller: QLPreviewController, context: Context) {
        if context.coordinator.url != url {
            context.coordinator.url = url
            controller.reloadData()
        }
    }

    @MainActor
    final class Coordinator: NSObject, QLPreviewControllerDataSource {
        var url: URL

        init(url: URL) {
            self.url = url
        }

        func numberOfPreviewItems(in controller: QLPreviewController) -> Int {
            1
        }

        func previewController(
            _ controller: QLPreviewController,
            previewItemAt index: Int
        ) -> any QLPreviewItem {
            url as NSURL
        }
    }
}

private struct RealityProceduralPreview: View {
    let title: String
    let fileURL: URL?

    var body: some View {
        ZStack(alignment: .bottomLeading) {
            RealityBoxCanvas(fileURL: fileURL)
                .ignoresSafeArea(edges: .bottom)

            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.fg)

                Text(fileURL?.lastPathComponent ?? "RealityKit stage ready")
                    .font(BeepTheme.Typography.monoPath)
                    .foregroundStyle(BeepTheme.muted)
            }
            .padding(12)
            .calmCard(fill: BeepTheme.sheet.opacity(0.92), radius: BeepTheme.radiusMd)
            .padding(16)
        }
    }
}

private struct RealityBoxCanvas: UIViewRepresentable {
    let fileURL: URL?

    func makeUIView(context: Context) -> ARView {
        let view = ARView(frame: .zero, cameraMode: .nonAR, automaticallyConfigureSession: false)
        view.environment.background = .color(UIColor(red: 0.07, green: 0.07, blue: 0.07, alpha: 1.0))

        let anchor = AnchorEntity(world: .zero)
        if let fileURL, let loaded = try? Entity.loadModel(contentsOf: fileURL) {
            anchor.addChild(loaded)
        } else {
            let mesh = MeshResource.generateBox(size: 0.14, cornerRadius: 0.018)
            var material = SimpleMaterial()
            material.color = .init(tint: UIColor(white: 0.78, alpha: 1.0))
            material.metallic = .float(0.35)
            material.roughness = .float(0.3)
            let entity = ModelEntity(mesh: mesh, materials: [material])
            entity.transform.rotation = simd_quatf(angle: .pi / 6, axis: SIMD3<Float>(0.4, 1.0, 0.15))
            anchor.addChild(entity)
        }

        let camera = PerspectiveCamera()
        camera.position = SIMD3<Float>(0, 0.08, 0.42)
        camera.look(at: .zero, from: camera.position, relativeTo: nil)
        anchor.addChild(camera)

        view.scene.addAnchor(anchor)
        return view
    }

    func updateUIView(_ uiView: ARView, context: Context) {}

    static func dismantleUIView(_ uiView: ARView, coordinator: ()) {
        uiView.scene.anchors.removeAll()
        uiView.session.pause()
    }
}

// MARK: - Lazy HTML Preview Sheet (Zero Idle WebKit Memory)

/// Content source for `HtmlPreviewSheet`.
public enum HtmlPreviewContent: Sendable, Equatable {
    case url(URL)
    case html(String, baseURL: URL?)
}

/// Lazy HTML/artifact preview sheet.
///
/// The `WKWebView` is allocated only when this sheet presents and explicitly torn down
/// inside `dismantleUIView` on dismiss so chat browsing carries zero idle WebKit memory.
public struct HtmlPreviewSheet: View {
    private let title: String
    private let content: HtmlPreviewContent
    @Environment(\.dismiss) private var dismiss
    @State private var isLoading = true
    @State private var reloadToken = 0

    public init(title: String = "Preview", content: HtmlPreviewContent) {
        self.title = title
        self.content = content
    }

    public static func defaultArtifactPreview(sessionTitle: String, branch: String?) -> HtmlPreviewContent {
        let branchText = branch ?? "main"
        let escapedTitle = sessionTitle
            .replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")
        let escapedBranch = branchText
            .replacingOccurrences(of: "&", with: "&amp;")
            .replacingOccurrences(of: "<", with: "&lt;")
            .replacingOccurrences(of: ">", with: "&gt;")

        let doc = """
        <!doctype html>
        <html lang="en">
        <head>
          <meta charset="utf-8" />
          <meta name="viewport" content="width=device-width, initial-scale=1" />
          <style>
            :root { color-scheme: dark light; }
            body {
              margin: 0;
              padding: 24px 20px;
              font-family: -apple-system, BlinkMacSystemFont, sans-serif;
              background: #111111;
              color: #E7E7E7;
              line-height: 1.5;
            }
            @media (prefers-color-scheme: light) {
              body { background: #F4F4F5; color: #18181B; }
              .card { background: #FAFAFA; border-color: #E4E4E7; }
              .mono { color: #636366; }
            }
            .card {
              background: #171717;
              border: 1px solid #262626;
              border-radius: 12px;
              padding: 16px;
            }
            h1 { font-size: 17px; font-weight: 600; margin: 0 0 6px; }
            p { font-size: 14px; margin: 0 0 12px; color: #8E8E93; }
            .mono {
              font-family: ui-monospace, SFMono-Regular, monospace;
              font-size: 12px;
              color: #8E8E93;
            }
          </style>
        </head>
        <body>
          <div class="card">
            <h1>\(escapedTitle)</h1>
            <p>Sandboxed session artifact preview. WebKit runs only while this sheet is open.</p>
            <div class="mono">branch: \(escapedBranch)</div>
          </div>
        </body>
        </html>
        """
        return .html(doc, baseURL: nil)
    }

    public var body: some View {
        NavigationStack {
            ZStack(alignment: .top) {
                BeepTheme.frame.ignoresSafeArea()

                LazySandboxedWebView(
                    content: content,
                    reloadToken: reloadToken,
                    isLoading: $isLoading
                )
                .ignoresSafeArea(edges: .bottom)

                if isLoading {
                    ProgressView()
                        .tint(BeepTheme.fg)
                        .padding(12)
                }
            }
            .navigationTitle(title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarLeading) {
                    Button {
                        BeepHaptics.lightTap()
                        reloadToken += 1
                    } label: {
                        Image(systemName: "arrow.clockwise")
                            .font(.system(size: 14, weight: .medium))
                            .foregroundStyle(BeepTheme.muted)
                    }
                    .accessibilityLabel("Reload preview")
                }

                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") {
                        dismiss()
                    }
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.fg)
                }
            }
        }
    }
}

private struct LazySandboxedWebView: UIViewRepresentable {
    let content: HtmlPreviewContent
    let reloadToken: Int
    @Binding var isLoading: Bool

    func makeCoordinator() -> Coordinator {
        Coordinator(isLoading: $isLoading)
    }

    func makeUIView(context: Context) -> WKWebView {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.defaultWebpagePreferences.allowsContentJavaScript = true

        let webView = WKWebView(frame: .zero, configuration: config)
        webView.isOpaque = false
        webView.backgroundColor = .clear
        webView.scrollView.backgroundColor = .clear
        webView.navigationDelegate = context.coordinator
        context.coordinator.load(content: content, token: reloadToken, into: webView)
        return webView
    }

    func updateUIView(_ webView: WKWebView, context: Context) {
        context.coordinator.isLoading = $isLoading
        if context.coordinator.lastContent != content || context.coordinator.lastToken != reloadToken {
            context.coordinator.load(content: content, token: reloadToken, into: webView)
        }
    }

    static func dismantleUIView(_ webView: WKWebView, coordinator: Coordinator) {
        webView.stopLoading()
        webView.navigationDelegate = nil
        webView.uiDelegate = nil
        webView.configuration.userContentController.removeAllScriptMessageHandlers()
        webView.configuration.userContentController.removeAllUserScripts()
        webView.loadHTMLString("", baseURL: nil)
    }

    @MainActor
    final class Coordinator: NSObject, WKNavigationDelegate {
        var isLoading: Binding<Bool>
        var lastContent: HtmlPreviewContent?
        var lastToken: Int = -1

        init(isLoading: Binding<Bool>) {
            self.isLoading = isLoading
        }

        func load(content: HtmlPreviewContent, token: Int, into webView: WKWebView) {
            lastContent = content
            lastToken = token
            isLoading.wrappedValue = true

            switch content {
            case let .url(url):
                webView.load(URLRequest(url: url))
            case let .html(markup, baseURL):
                webView.loadHTMLString(markup, baseURL: baseURL)
            }
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation?) {
            isLoading.wrappedValue = false
        }

        func webView(
            _ webView: WKWebView,
            didFail navigation: WKNavigation?,
            withError error: any Error
        ) {
            isLoading.wrappedValue = false
        }

        func webView(
            _ webView: WKWebView,
            didFailProvisionalNavigation navigation: WKNavigation?,
            withError error: any Error
        ) {
            isLoading.wrappedValue = false
        }
    }
}
