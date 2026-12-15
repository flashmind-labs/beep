import SwiftUI

/// Machines screen showing mesh connectivity, QR pairing action, and online/offline machine rows.
public struct MachinesView: View {
    @Bindable private var store: BeepStore

    public init(store: BeepStore) {
        self.store = store
    }

    private var onlineMachines: [MobileMachine] {
        store.machines.filter(\.online)
    }

    private var offlineMachines: [MobileMachine] {
        store.machines.filter { !$0.online }
    }

    public var body: some View {
        NavigationStack {
            ZStack {
                BeepTheme.frame.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 22) {
                        meshHeaderCard

                        if !onlineMachines.isEmpty {
                            machineSection(title: "Online", rows: onlineMachines)
                        }

                        if !offlineMachines.isEmpty {
                            machineSection(title: "Offline", rows: offlineMachines)
                        }
                    }
                    .padding(16)
                }
            }
            .navigationTitle("Machines")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button {
                        BeepHaptics.lightTap()
                        store.isPresentingPairingScanner = true
                    } label: {
                        HStack(spacing: 5) {
                            Image(systemName: "qrcode.viewfinder")
                                .font(.system(size: 13, weight: .medium))
                            Text("Pair")
                                .font(BeepTheme.Typography.control)
                        }
                        .foregroundStyle(BeepTheme.fg)
                    }
                }
            }
        }
    }

    private var meshHeaderCard: some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(meshHeadline)
                    .font(BeepTheme.Typography.headline)
                    .foregroundStyle(BeepTheme.fg)

                Text(meshSubtitle)
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.muted)
            }

            Spacer(minLength: 8)

            Button {
                BeepHaptics.lightTap()
                store.isPresentingPairingScanner = true
            } label: {
                Text("Scan QR")
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.frame)
                    .padding(.horizontal, 12)
                    .frame(height: BeepTheme.controlHeight)
                    .background(
                        BeepTheme.fg,
                        in: RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                    )
            }
            .buttonStyle(.plain)
        }
        .padding(14)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
    }

    private func machineSection(title: String, rows: [MobileMachine]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader(title, count: rows.count)

            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.element.id) { index, machine in
                    MachineRowView(machine: machine)

                    if index < rows.count - 1 {
                        Rectangle()
                            .fill(BeepTheme.hairline)
                            .frame(height: 1)
                    }
                }
            }
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
        }
    }

    private var meshHeadline: String {
        switch store.meshBanner {
        case .opening:
            "Opening iroh mesh..."
        case let .ready(_, onlineMachines):
            "\(onlineMachines) \(onlineMachines == 1 ? "machine" : "machines") reachable"
        case .unpaired:
            "Phone is not paired"
        case .failed:
            "Mesh connection degraded"
        }
    }

    private var meshSubtitle: String {
        switch store.meshBanner {
        case .opening:
            "Checking signed peers and direct UDP paths."
        case .ready:
            "Direct peer connection stays active even while your desktop is asleep."
        case .unpaired:
            "Mint a five-minute phone ticket from Beep desktop to join."
        case let .failed(message):
            message
        }
    }
}

private struct MachineRowView: View {
    let machine: MobileMachine

    var body: some View {
        HStack(spacing: 10) {
            ZStack {
                Circle()
                    .fill(machine.online ? BeepTheme.ok : BeepTheme.dim.opacity(0.55))
                    .frame(width: 7, height: 7)
            }
            .frame(width: BeepTheme.statusSlotSize, height: BeepTheme.statusSlotSize)

            VStack(alignment: .leading, spacing: 2) {
                Text(machine.name)
                    .font(BeepTheme.Typography.body)
                    .foregroundStyle(machine.online ? BeepTheme.fg : BeepTheme.muted)

                Text(statusDetail)
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.muted)
            }

            Spacer(minLength: 8)

            if machine.runningSessions > 0 {
                Text("\(machine.runningSessions) active")
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.ok)
            } else {
                Text(machine.online ? "Idle" : "Offline")
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.dim)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 11)
    }

    private var statusDetail: String {
        if !machine.online {
            return "Last seen on signed mesh"
        }
        if machine.runningSessions == 1 {
            return "1 running agent session"
        }
        if machine.runningSessions > 1 {
            return "\(machine.runningSessions) running agent sessions"
        }
        return "Connected over iroh"
    }
}
