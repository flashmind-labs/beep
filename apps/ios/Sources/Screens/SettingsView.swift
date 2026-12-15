import SwiftUI

/// Uniform Calm settings screen for theme appearance, notifications, Live Activities, haptics, and mesh pairing.
public struct SettingsView: View {
    @Bindable private var store: BeepStore

    public init(store: BeepStore) {
        self.store = store
    }

    private var backendLabel: String {
        #if canImport(beep_mobile_ffiFFI)
        return BeepBackendFactory.isRunningForPreviews ? "Preview Seed" : "BeepMobileCore (UniFFI)"
        #else
        return "Offline Preview"
        #endif
    }

    public var body: some View {
        NavigationStack {
            ZStack {
                BeepTheme.frame.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 22) {
                        appearanceSection
                        attentionSection
                        meshSection
                        liveActivityPreviewSection
                        aboutSection
                    }
                    .padding(16)
                }
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
        }
    }

    // MARK: - Sections

    private var appearanceSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader("Appearance")

            VStack(alignment: .leading, spacing: 12) {
                HStack {
                    Text("Theme")
                        .font(BeepTheme.Typography.body)
                        .foregroundStyle(BeepTheme.fg)

                    Spacer(minLength: 8)

                    Picker("Theme", selection: $store.appearanceMode) {
                        ForEach(BeepAppearanceMode.allCases) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                    .pickerStyle(.segmented)
                    .frame(maxWidth: 210)
                    .onChange(of: store.appearanceMode) { _, _ in
                        BeepHaptics.selectionChanged()
                    }
                }

                Text("Calm uses a pure achromatic surface ladder with amber only for questions and emerald for running or finished work.")
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.muted)
            }
            .padding(14)
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
        }
    }

    private var attentionSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader("Attention")

            VStack(spacing: 0) {
                SettingsToggleRow(
                    title: "Needs-you alerts",
                    subtitle: "Notify when an agent pauses for approval",
                    isOn: $store.notificationsEnabled
                )

                Rectangle()
                    .fill(BeepTheme.hairline)
                    .frame(height: 1)

                SettingsToggleRow(
                    title: "Lock Screen Live Activity",
                    subtitle: "Pin active or waiting sessions to Dynamic Island",
                    isOn: $store.liveActivitiesEnabled
                )

                Rectangle()
                    .fill(BeepTheme.hairline)
                    .frame(height: 1)

                SettingsToggleRow(
                    title: "Haptic feedback",
                    subtitle: "Subtle taps on replies, copy, and approvals",
                    isOn: $store.hapticsEnabled
                )
            }
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
        }
    }

    private var meshSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader("Mesh")

            VStack(spacing: 0) {
                Button {
                    BeepHaptics.lightTap()
                    store.isPresentingPairingScanner = true
                } label: {
                    HStack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Pair with desktop QR code")
                                .font(BeepTheme.Typography.body)
                                .foregroundStyle(BeepTheme.fg)
                            Text("Scan a one-use five-minute pairing ticket")
                                .font(BeepTheme.Typography.caption)
                                .foregroundStyle(BeepTheme.muted)
                        }

                        Spacer(minLength: 8)

                        Image(systemName: "qrcode.viewfinder")
                            .font(.system(size: 16, weight: .regular))
                            .foregroundStyle(BeepTheme.muted)
                    }
                    .padding(.horizontal, 14)
                    .padding(.vertical, 12)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
        }
    }

    private var liveActivityPreviewSection: some View {
        let sampleRow = store.needsYouSessions.first ?? store.workingSessions.first

        return VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader("Lock Screen preview")

            BeepAgentLockScreenBanner(
                attributes: BeepAgentAttributes(
                    sessionKey: sampleRow?.sessionKey ?? "preview:sess-101",
                    projectName: sampleRow?.projectName ?? "acme/widget",
                    machineName: sampleRow?.machineName ?? "macbook",
                    agent: sampleRow?.agent ?? "claude"
                ),
                content: BeepAgentAttributes.ContentState(
                    headline: sampleRow?.title ?? "Approve schema migration before integration run",
                    detail: sampleRow?.doing ?? "Waiting for confirmation",
                    state: sampleRow?.status.indicatorState ?? .needsYou,
                    needsYouTotal: max(1, store.needsYouSessions.count),
                    workingTotal: store.workingSessions.count
                )
            )
            .clipShape(RoundedRectangle(cornerRadius: BeepTheme.radiusLg, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: BeepTheme.radiusLg, style: .continuous)
                    .strokeBorder(BeepTheme.hairline, lineWidth: 1)
            )
        }
    }

    private var aboutSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader("About")

            VStack(spacing: 0) {
                SettingsKeyValueRow(label: "Bundle", value: "com.flashmind.beep")
                Rectangle().fill(BeepTheme.hairline).frame(height: 1)
                SettingsKeyValueRow(label: "Version", value: "0.4.0")
                Rectangle().fill(BeepTheme.hairline).frame(height: 1)
                SettingsKeyValueRow(label: "Core", value: backendLabel)
            }
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
        }
    }
}

private struct SettingsToggleRow: View {
    let title: String
    let subtitle: String
    @Binding var isOn: Bool

    var body: some View {
        Toggle(isOn: $isOn) {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .font(BeepTheme.Typography.body)
                    .foregroundStyle(BeepTheme.fg)
                Text(subtitle)
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.muted)
            }
        }
        .tint(BeepTheme.ok)
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }
}

private struct SettingsKeyValueRow: View {
    let label: String
    let value: String

    var body: some View {
        HStack {
            Text(label)
                .font(BeepTheme.Typography.body)
                .foregroundStyle(BeepTheme.fg)

            Spacer(minLength: 8)

            Text(value)
                .font(BeepTheme.Typography.monoPath)
                .foregroundStyle(BeepTheme.muted)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 11)
    }
}
