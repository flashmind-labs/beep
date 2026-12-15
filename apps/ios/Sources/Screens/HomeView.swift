import SwiftUI

/// Calm Home B screen: open Needs You cards with quick answer buttons, Working rows,
/// Unread Finished rows, and a bottom quick-start composer.
public struct HomeView: View {
    @Bindable private var store: BeepStore
    @State private var navigationPath: [MobileSessionRow] = []
    @State private var composerPrompt = ""
    @FocusState private var isComposerFocused: Bool

    public init(store: BeepStore) {
        self.store = store
    }

    public var body: some View {
        NavigationStack(path: $navigationPath) {
            ZStack {
                BeepTheme.frame.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 22) {
                        meshStatusCard

                        if !store.needsYouSessions.isEmpty {
                            needsYouSection
                        }

                        if !store.workingSessions.isEmpty {
                            sessionListSection(
                                title: "Working",
                                rows: store.workingSessions
                            )
                        }

                        if !store.unreadFinishedSessions.isEmpty {
                            sessionListSection(
                                title: "Finished",
                                rows: store.unreadFinishedSessions
                            )
                        }

                        if store.needsYouSessions.isEmpty
                            && store.workingSessions.isEmpty
                            && store.unreadFinishedSessions.isEmpty
                        {
                            calmEmptyState
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 12)
                    .padding(.bottom, 96)
                }
                .scrollDismissesKeyboard(.interactively)
            }
            .safeAreaInset(edge: .bottom) {
                homeQuickComposer
            }
            .navigationTitle("Beep")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    meshPillButton
                }
            }
            .navigationDestination(for: MobileSessionRow.self) { row in
                SessionChatView(store: store, sessionRow: row)
            }
        }
    }

    // MARK: - Sections

    @ViewBuilder
    private var meshStatusCard: some View {
        switch store.meshBanner {
        case .opening:
            HStack(spacing: 10) {
                StatusIndicator(state: .working)
                Text("Connecting to mesh...")
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.muted)
                Spacer(minLength: 0)
            }
            .padding(12)
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)

        case .unpaired:
            HStack(spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("Not paired with a desktop")
                        .font(BeepTheme.Typography.headline)
                        .foregroundStyle(BeepTheme.fg)
                    Text("Scan a pairing code from Beep desktop to reach your machines.")
                        .font(BeepTheme.Typography.secondary)
                        .foregroundStyle(BeepTheme.muted)
                }

                Spacer(minLength: 8)

                Button {
                    BeepHaptics.lightTap()
                    store.isPresentingPairingScanner = true
                } label: {
                    Text("Pair")
                        .font(BeepTheme.Typography.control)
                        .foregroundStyle(BeepTheme.frame)
                        .padding(.horizontal, 14)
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

        case let .failed(message):
            HStack(spacing: 10) {
                StatusIndicator(state: .failed)
                Text(message)
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.err)
                Spacer(minLength: 0)
            }
            .padding(12)
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)

        case .ready:
            EmptyView()
        }
    }

    private var needsYouSection: some View {
        VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader("Needs you", count: store.needsYouSessions.count)

            ForEach(store.needsYouSessions, id: \.sessionKey) { row in
                NeedsYouCard(
                    row: row,
                    answers: store.quickAnswers(for: row),
                    onOpen: {
                        open(row)
                    },
                    onAnswer: { choice in
                        store.answerNeedsYou(row, answer: choice)
                    },
                    onLater: {
                        store.deferSession(row)
                    }
                )
            }
        }
    }

    private func sessionListSection(title: String, rows: [MobileSessionRow]) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            CalmSectionHeader(title, count: rows.count)

            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.element.sessionKey) { index, row in
                    Button {
                        open(row)
                    } label: {
                        CalmSessionRowView(row: row)
                    }
                    .buttonStyle(.plain)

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

    private var calmEmptyState: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("All quiet")
                .font(BeepTheme.Typography.headline)
                .foregroundStyle(BeepTheme.fg)

            Text("No sessions are waiting on you right now. Start a task below or open Projects to browse history.")
                .font(BeepTheme.Typography.secondary)
                .foregroundStyle(BeepTheme.muted)

            Button {
                isComposerFocused = true
            } label: {
                Text("Start a session")
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.fg)
                    .padding(.horizontal, 12)
                    .frame(height: BeepTheme.controlHeight)
                    .calmCard(fill: BeepTheme.elevated, radius: BeepTheme.radiusMd, borderColor: BeepTheme.hairlineStrong)
            }
            .buttonStyle(.plain)
            .padding(.top, 4)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
    }

    private var meshPillButton: some View {
        Button {
            BeepHaptics.selectionChanged()
            store.selectedTab = .machines
        } label: {
            HStack(spacing: 6) {
                Circle()
                    .fill(store.onlineMachineCount > 0 ? BeepTheme.ok : BeepTheme.dim)
                    .frame(width: 6, height: 6)

                Text("\(store.onlineMachineCount) online")
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.muted)
            }
            .padding(.horizontal, 9)
            .padding(.vertical, 5)
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusSm)
        }
        .buttonStyle(.plain)
    }

    private var homeQuickComposer: some View {
        HStack(alignment: .bottom, spacing: 10) {
            TextField("Ask an agent or start a task...", text: $composerPrompt, axis: .vertical)
                .font(BeepTheme.Typography.body)
                .foregroundStyle(BeepTheme.fg)
                .lineLimit(1...4)
                .focused($isComposerFocused)

            Button {
                submitNewSession()
            } label: {
                Image(systemName: "arrow.up")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(canSubmit ? BeepTheme.frame : BeepTheme.dim)
                    .frame(width: 28, height: 28)
                    .background(
                        canSubmit ? BeepTheme.fg : BeepTheme.activePill,
                        in: Circle()
                    )
            }
            .buttonStyle(.plain)
            .disabled(!canSubmit)
            .accessibilityLabel("Start session")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .calmCard(fill: BeepTheme.elevated, radius: BeepTheme.radiusLg, borderColor: BeepTheme.hairlineStrong)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(BeepTheme.frame.opacity(0.94))
    }

    private var canSubmit: Bool {
        !composerPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func open(_ row: MobileSessionRow) {
        store.selectSession(row)
        navigationPath.append(row)
    }

    private func submitNewSession() {
        let prompt = composerPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !prompt.isEmpty else { return }
        composerPrompt = ""
        isComposerFocused = false

        let defaultProject = store.sortedProjects.first
        store.startSession(
            projectId: defaultProject?.id,
            cwd: defaultProject?.localPath,
            prompt: prompt
        )
        if let created = store.openSession?.row {
            navigationPath.append(created)
        }
    }
}

// MARK: - Home B Needs You Card

private struct NeedsYouCard: View {
    let row: MobileSessionRow
    let answers: [String]
    let onOpen: () -> Void
    let onAnswer: (String) -> Void
    let onLater: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Button(action: onOpen) {
                VStack(alignment: .leading, spacing: 8) {
                    HStack(spacing: 8) {
                        StatusIndicator(status: row.status)

                        ProjectFaceView(name: row.projectName ?? row.machineName, size: 20)

                        Text(row.projectName ?? row.machineName)
                            .font(BeepTheme.Typography.caption)
                            .foregroundStyle(BeepTheme.muted)
                            .lineLimit(1)

                        Text("· \(row.machineName)")
                            .font(BeepTheme.Typography.caption)
                            .foregroundStyle(BeepTheme.dim)
                            .lineLimit(1)

                        Spacer(minLength: 6)

                        Text(row.updatedLabel)
                            .font(BeepTheme.Typography.caption)
                            .foregroundStyle(BeepTheme.dim)
                    }

                    Text(row.title)
                        .font(BeepTheme.Typography.headline)
                        .foregroundStyle(BeepTheme.fg)
                        .multilineTextAlignment(.leading)

                    if let doing = row.doing, !doing.isEmpty {
                        Text(doing)
                            .font(BeepTheme.Typography.secondary)
                            .foregroundStyle(BeepTheme.muted)
                            .multilineTextAlignment(.leading)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .buttonStyle(.plain)

            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(Array(answers.enumerated()), id: \.offset) { index, choice in
                        Button {
                            onAnswer(choice)
                        } label: {
                            Text(choice)
                                .font(BeepTheme.Typography.control)
                                .foregroundStyle(index == 0 ? BeepTheme.frame : BeepTheme.fg)
                                .padding(.horizontal, 12)
                                .frame(height: BeepTheme.controlHeight)
                                .background(
                                    index == 0 ? BeepTheme.fg : BeepTheme.elevated,
                                    in: RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                                )
                                .overlay(
                                    RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                                        .strokeBorder(
                                            index == 0 ? BeepTheme.fg : BeepTheme.hairlineStrong,
                                            lineWidth: 1
                                        )
                                )
                        }
                        .buttonStyle(.plain)
                    }

                    Button(action: onLater) {
                        Text("Later")
                            .font(BeepTheme.Typography.control)
                            .foregroundStyle(BeepTheme.muted)
                            .padding(.horizontal, 10)
                            .frame(height: BeepTheme.controlHeight)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
        .padding(14)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
    }
}

// MARK: - Shared Calm Session Row

public struct CalmSessionRowView: View {
    private let row: MobileSessionRow
    private let showProjectFace: Bool

    public init(row: MobileSessionRow, showProjectFace: Bool = true) {
        self.row = row
        self.showProjectFace = showProjectFace
    }

    public var body: some View {
        HStack(alignment: .center, spacing: 10) {
            StatusIndicator(status: row.status)

            VStack(alignment: .leading, spacing: 3) {
                Text(row.title)
                    .font(BeepTheme.Typography.body)
                    .foregroundStyle(BeepTheme.fg)
                    .lineLimit(1)

                HStack(spacing: 6) {
                    if let attention = row.status.attentionLabel {
                        Text(attention)
                            .font(BeepTheme.Typography.caption)
                            .foregroundStyle(row.status == .failed ? BeepTheme.err : BeepTheme.needsYou)
                    } else if let doing = row.doing, !doing.isEmpty {
                        Text(doing)
                            .font(BeepTheme.Typography.secondary)
                            .foregroundStyle(BeepTheme.muted)
                            .lineLimit(1)
                    } else {
                        Text("\(row.agent) · \(row.machineName)")
                            .font(BeepTheme.Typography.secondary)
                            .foregroundStyle(BeepTheme.muted)
                            .lineLimit(1)
                    }

                    if row.changedFiles > 0 {
                        Text("· \(row.changedFiles)f")
                            .font(BeepTheme.Typography.monoCount)
                            .foregroundStyle(BeepTheme.dim)
                    }
                }
            }

            Spacer(minLength: 8)

            if showProjectFace, let projectName = row.projectName {
                ProjectFaceView(name: projectName, size: 20)
            }

            Text(row.updatedLabel)
                .font(BeepTheme.Typography.caption)
                .foregroundStyle(BeepTheme.dim)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 11)
        .contentShape(Rectangle())
    }
}
