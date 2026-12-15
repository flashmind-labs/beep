import SwiftUI
import VisionKit

/// Native VisionKit (`DataScannerViewController`) QR pairing sheet for scanning one-use
/// Beep desktop pairing tickets, with a manual ticket field for simulator and clipboard pairing.
public struct QrPairingSheet: View {
    private let onPaired: (String) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var manualTicket = ""
    @State private var scannerError: String?

    public init(onPaired: @escaping (String) -> Void) {
        self.onPaired = onPaired
    }

    private var canUseLiveScanner: Bool {
        DataScannerViewController.isSupported && DataScannerViewController.isAvailable
    }

    public var body: some View {
        NavigationStack {
            ZStack {
                BeepTheme.frame.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 18) {
                        VStack(alignment: .leading, spacing: 6) {
                            Text("Pair with Beep desktop")
                                .font(BeepTheme.Typography.screenTitle)
                                .foregroundStyle(BeepTheme.fg)

                            Text("Open Settings -> Pair Phone on your desktop and scan the five-minute pairing QR code.")
                                .font(BeepTheme.Typography.secondary)
                                .foregroundStyle(BeepTheme.muted)
                        }

                        scannerViewport
                            .frame(height: 280)
                            .clipShape(RoundedRectangle(cornerRadius: BeepTheme.radiusLg, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: BeepTheme.radiusLg, style: .continuous)
                                    .strokeBorder(BeepTheme.hairline, lineWidth: 1)
                            )

                        if let scannerError {
                            Text(scannerError)
                                .font(BeepTheme.Typography.caption)
                                .foregroundStyle(BeepTheme.err)
                        }

                        manualEntryCard
                    }
                    .padding(16)
                }
            }
            .navigationTitle("Pair Phone")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Cancel") {
                        dismiss()
                    }
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.muted)
                }
            }
        }
    }

    @ViewBuilder
    private var scannerViewport: some View {
        if canUseLiveScanner {
            ZStack {
                VisionQrScannerRepresentable(
                    onCodeScanned: { payload in
                        submit(ticket: payload)
                    },
                    onScannerError: { message in
                        scannerError = message
                    }
                )

                RoundedRectangle(cornerRadius: BeepTheme.radiusLg, style: .continuous)
                    .strokeBorder(BeepTheme.fg.opacity(0.35), lineWidth: 1.5)
                    .frame(width: 188, height: 188)
                    .allowsHitTesting(false)
            }
        } else {
            VStack(spacing: 10) {
                Image(systemName: "qrcode.viewfinder")
                    .font(.system(size: 36, weight: .light))
                    .foregroundStyle(BeepTheme.muted)

                Text("Camera scanner unavailable on this device")
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.fg)

                Text("Paste a desktop pairing ticket below.")
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.muted)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(BeepTheme.sheet)
        }
    }

    private var manualEntryCard: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Or paste ticket")
                .font(BeepTheme.Typography.sectionLabel)
                .foregroundStyle(BeepTheme.muted)

            TextField("beepticket1...", text: $manualTicket)
                .font(BeepTheme.Typography.monoPath)
                .foregroundStyle(BeepTheme.fg)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .padding(.horizontal, 12)
                .frame(height: 38)
                .background(
                    BeepTheme.elevated,
                    in: RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                        .strokeBorder(BeepTheme.hairlineStrong, lineWidth: 1)
                )

            Button {
                submit(ticket: manualTicket)
            } label: {
                Text("Join mesh")
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.frame)
                    .frame(maxWidth: .infinity)
                    .frame(height: 36)
                    .background(
                        BeepTheme.fg.opacity(manualTicket.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? 0.35 : 1.0),
                        in: RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                    )
            }
            .buttonStyle(.plain)
            .disabled(manualTicket.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
        }
        .padding(14)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
    }

    private func submit(ticket: String) {
        let cleaned = ticket.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty else { return }
        onPaired(cleaned)
        dismiss()
    }
}

private struct VisionQrScannerRepresentable: UIViewControllerRepresentable {
    let onCodeScanned: (String) -> Void
    let onScannerError: (String) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(onCodeScanned: onCodeScanned)
    }

    func makeUIViewController(context: Context) -> DataScannerViewController {
        let controller = DataScannerViewController(
            recognizedDataTypes: [.barcode(symbologies: [.qr])],
            qualityLevel: .balanced,
            recognizesMultipleItems: false,
            isHighFrameRateTrackingEnabled: false,
            isPinchToZoomEnabled: true,
            isGuidanceEnabled: false,
            isHighlightingEnabled: true
        )
        controller.delegate = context.coordinator
        do {
            try controller.startScanning()
        } catch {
            onScannerError(error.localizedDescription)
        }
        return controller
    }

    func updateUIViewController(_ uiViewController: DataScannerViewController, context: Context) {}

    static func dismantleUIViewController(
        _ uiViewController: DataScannerViewController,
        coordinator: Coordinator
    ) {
        if uiViewController.isScanning {
            uiViewController.stopScanning()
        }
        uiViewController.delegate = nil
    }

    @MainActor
    final class Coordinator: NSObject, DataScannerViewControllerDelegate {
        private let onCodeScanned: (String) -> Void
        private var didEmit = false

        init(onCodeScanned: @escaping (String) -> Void) {
            self.onCodeScanned = onCodeScanned
        }

        func dataScanner(
            _ dataScanner: DataScannerViewController,
            didAdd addedItems: [RecognizedItem],
            allItems: [RecognizedItem]
        ) {
            guard !didEmit else { return }
            for item in addedItems {
                if case let .barcode(barcode) = item,
                   let payload = barcode.payloadStringValue,
                   !payload.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                {
                    didEmit = true
                    dataScanner.stopScanning()
                    onCodeScanned(payload)
                    return
                }
            }
        }

        func dataScanner(
            _ dataScanner: DataScannerViewController,
            didTapOn item: RecognizedItem
        ) {
            guard !didEmit else { return }
            if case let .barcode(barcode) = item,
               let payload = barcode.payloadStringValue,
               !payload.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            {
                didEmit = true
                dataScanner.stopScanning()
                onCodeScanned(payload)
            }
        }
    }
}
