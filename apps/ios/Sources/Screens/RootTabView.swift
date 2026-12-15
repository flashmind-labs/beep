import SwiftUI

/// Root tab shell hosting Home, Projects, Machines, and Settings.
public struct RootTabView: View {
    @Bindable private var store: BeepStore

    public init(store: BeepStore) {
        self.store = store
    }

    public var body: some View {
        ZStack(alignment: .top) {
            TabView(selection: $store.selectedTab) {
                HomeView(store: store)
                    .tabItem {
                        Label("Home", systemImage: "circle.grid.2x2")
                    }
                    .tag(BeepRootTab.home)
                    .badge(store.needsYouSessions.count)

                ProjectsView(store: store)
                    .tabItem {
                        Label("Projects", systemImage: "folder")
                    }
                    .tag(BeepRootTab.projects)

                MachinesView(store: store)
                    .tabItem {
                        Label("Machines", systemImage: "server.rack")
                    }
                    .tag(BeepRootTab.machines)

                SettingsView(store: store)
                    .tabItem {
                        Label("Settings", systemImage: "slider.horizontal.3")
                    }
                    .tag(BeepRootTab.settings)
            }
            .tint(BeepTheme.fg)

            bannerOverlay
        }
        .sheet(isPresented: $store.isPresentingPairingScanner) {
            QrPairingSheet { ticket in
                store.pairWithQrTicket(ticket)
            }
        }
    }

    @ViewBuilder
    private var bannerOverlay: some View {
        if let error = store.latestError {
            ToastBanner(
                message: error,
                accent: BeepTheme.err,
                onDismiss: { store.dismissError() }
            )
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .transition(.opacity)
        } else if let notice = store.latestNotice {
            ToastBanner(
                message: notice,
                accent: BeepTheme.ok,
                onDismiss: { store.dismissNotice() }
            )
            .padding(.horizontal, 16)
            .padding(.top, 8)
            .transition(.opacity)
        }
    }
}

private struct ToastBanner: View {
    let message: String
    let accent: Color
    let onDismiss: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Circle()
                .fill(accent)
                .frame(width: 7, height: 7)

            Text(message)
                .font(BeepTheme.Typography.secondary)
                .foregroundStyle(BeepTheme.fg)
                .lineLimit(2)

            Spacer(minLength: 8)

            Button(action: onDismiss) {
                Image(systemName: "xmark")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(BeepTheme.muted)
                    .frame(width: 24, height: 24)
            }
            .buttonStyle(.plain)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .calmCard(fill: BeepTheme.elevated, radius: BeepTheme.radiusMd, borderColor: BeepTheme.hairlineStrong)
    }
}
