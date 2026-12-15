import SwiftUI

/// Codable, extension-safe status state shared between the main app and Live Activity extension.
/// Precedence: `needsYou > working > failed > unread > idle`.
public enum BeepIndicatorState: String, Codable, Sendable, Equatable, Hashable {
    case needsYou
    case working
    case failed
    case unread
    case idle
}

/// Fixed 14x14pt single-slot status indicator.
///
/// Reserves one consistent leading slot so row titles align vertically and a row never
/// stacks a spinner next to a dot:
/// - `needsYou`: 7pt amber dot
/// - `working`: crisp 10pt emerald ring arc (rotates smoothly unless Reduce Motion is enabled)
/// - `failed`: 7pt red dot
/// - `unread`: 7pt emerald dot
/// - `idle`: empty 14pt spacer
public struct StatusIndicator: View {
    private let state: BeepIndicatorState
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var isSpinning = false

    public init(state: BeepIndicatorState) {
        self.state = state
    }

    public var body: some View {
        ZStack {
            switch state {
            case .needsYou:
                Circle()
                    .fill(BeepTheme.needsYou)
                    .frame(width: 7, height: 7)

            case .working:
                WorkingRingArc(reduceMotion: reduceMotion, isSpinning: isSpinning)

            case .failed:
                Circle()
                    .fill(BeepTheme.err)
                    .frame(width: 7, height: 7)

            case .unread:
                Circle()
                    .fill(BeepTheme.ok)
                    .frame(width: 7, height: 7)

            case .idle:
                Color.clear
            }
        }
        .frame(width: BeepTheme.statusSlotSize, height: BeepTheme.statusSlotSize)
        .onAppear {
            updateSpin(for: state)
        }
        .onChange(of: state) { _, newValue in
            updateSpin(for: newValue)
        }
        .accessibilityLabel(accessibilityText)
    }

    private func updateSpin(for target: BeepIndicatorState) {
        if target == .working && !reduceMotion {
            isSpinning = true
        } else {
            isSpinning = false
        }
    }

    private var accessibilityText: String {
        switch state {
        case .needsYou: "Needs you"
        case .working: "Working"
        case .failed: "Failed"
        case .unread: "Finished, unread"
        case .idle: "Idle"
        }
    }
}

private struct WorkingRingArc: View {
    let reduceMotion: Bool
    let isSpinning: Bool

    var body: some View {
        ZStack {
            Circle()
                .stroke(BeepTheme.ok.opacity(0.22), lineWidth: 1.5)
                .frame(width: 10, height: 10)

            Circle()
                .trim(from: 0.0, to: 0.68)
                .stroke(
                    BeepTheme.ok,
                    style: StrokeStyle(lineWidth: 1.5, lineCap: .round)
                )
                .frame(width: 10, height: 10)
                .rotationEffect(.degrees(isSpinning && !reduceMotion ? 360 : -90))
                .animation(
                    isSpinning && !reduceMotion
                        ? .linear(duration: 1.05).repeatForever(autoreverses: false)
                        : .default,
                    value: isSpinning
                )
        }
    }
}
