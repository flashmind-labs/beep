import SwiftUI

/// Calm Projects A screen: active project cards, quiet projects list, and project-scoped sessions.
public struct ProjectsView: View {
    @Bindable private var store: BeepStore

    public init(store: BeepStore) {
        self.store = store
    }

    private var activeProjects: [MobileProject] {
        store.sortedProjects.filter { project in
            store.status(forProject: project) != .idle
        }
    }

    private var quietProjects: [MobileProject] {
        store.sortedProjects.filter { project in
            store.status(forProject: project) == .idle
        }
    }

    public var body: some View {
        NavigationStack {
            ZStack {
                BeepTheme.frame.ignoresSafeArea()

                ScrollView {
                    VStack(alignment: .leading, spacing: 22) {
                        if !activeProjects.isEmpty {
                            VStack(alignment: .leading, spacing: 10) {
                                CalmSectionHeader("Active", count: activeProjects.count)

                                ForEach(activeProjects) { project in
                                    NavigationLink(value: project) {
                                        ActiveProjectCard(
                                            project: project,
                                            status: store.status(forProject: project),
                                            statusLine: store.statusLine(forProject: project)
                                        )
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                        }

                        if !quietProjects.isEmpty {
                            VStack(alignment: .leading, spacing: 10) {
                                CalmSectionHeader("Quiet", count: quietProjects.count)

                                VStack(spacing: 0) {
                                    ForEach(Array(quietProjects.enumerated()), id: \.element.id) { index, project in
                                        NavigationLink(value: project) {
                                            QuietProjectRow(
                                                project: project,
                                                statusLine: store.statusLine(forProject: project)
                                            )
                                        }
                                        .buttonStyle(.plain)

                                        if index < quietProjects.count - 1 {
                                            Rectangle()
                                                .fill(BeepTheme.hairline)
                                                .frame(height: 1)
                                        }
                                    }
                                }
                                .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
                            }
                        }

                        if store.projects.isEmpty {
                            VStack(alignment: .leading, spacing: 8) {
                                Text("No shared projects yet")
                                    .font(BeepTheme.Typography.headline)
                                    .foregroundStyle(BeepTheme.fg)

                                Text("Pair with your desktop to sync projects across your mesh.")
                                    .font(BeepTheme.Typography.secondary)
                                    .foregroundStyle(BeepTheme.muted)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(16)
                            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
                        }
                    }
                    .padding(16)
                }
            }
            .navigationTitle("Projects")
            .navigationBarTitleDisplayMode(.inline)
            .navigationDestination(for: MobileProject.self) { project in
                ProjectSessionsView(store: store, project: project)
            }
            .navigationDestination(for: MobileSessionRow.self) { row in
                SessionChatView(store: store, sessionRow: row)
            }
        }
    }
}

private struct ActiveProjectCard: View {
    let project: MobileProject
    let status: MobileRowStatus
    let statusLine: String

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 10) {
                ProjectFaceView(name: project.name, size: 28)

                VStack(alignment: .leading, spacing: 2) {
                    Text(project.name)
                        .font(BeepTheme.Typography.headline)
                        .foregroundStyle(BeepTheme.fg)
                        .lineLimit(1)

                    Text(statusLine)
                        .font(BeepTheme.Typography.secondary)
                        .foregroundStyle(status == .needsYou ? BeepTheme.needsYou : BeepTheme.muted)
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                StatusIndicator(status: status)
            }

            if let path = project.localPath, !path.isEmpty {
                Text(path)
                    .font(BeepTheme.Typography.monoPath)
                    .foregroundStyle(BeepTheme.dim)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
        .padding(14)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
    }
}

private struct QuietProjectRow: View {
    let project: MobileProject
    let statusLine: String

    var body: some View {
        HStack(spacing: 10) {
            ProjectFaceView(name: project.name, size: 24)

            Text(project.name)
                .font(BeepTheme.Typography.body)
                .foregroundStyle(BeepTheme.fg)
                .lineLimit(1)

            Spacer(minLength: 8)

            Text(statusLine)
                .font(BeepTheme.Typography.caption)
                .foregroundStyle(BeepTheme.dim)
                .lineLimit(1)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 11)
        .contentShape(Rectangle())
    }
}

// MARK: - Project-Scoped Sessions View

private struct ProjectSessionsView: View {
    @Bindable var store: BeepStore
    let project: MobileProject
    @State private var newSessionPrompt = ""
    @State private var selectedModelKey: String = ""
    @FocusState private var isComposerFocused: Bool

    private var projectSessions: [MobileSessionRow] {
        store.sessions(forProject: project.id)
    }

    private var currentModelChoice: MobileModelChoice? {
        store.models.first(where: { $0.choiceKey == selectedModelKey }) ?? store.models.first
    }

    var body: some View {
        ZStack {
            BeepTheme.frame.ignoresSafeArea()

            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    projectHeaderCard

                    if !projectSessions.isEmpty {
                        VStack(alignment: .leading, spacing: 10) {
                            CalmSectionHeader("Sessions", count: projectSessions.count)

                            VStack(spacing: 0) {
                                ForEach(Array(projectSessions.enumerated()), id: \.element.sessionKey) { index, row in
                                    NavigationLink(value: row) {
                                        CalmSessionRowView(row: row, showProjectFace: false)
                                    }
                                    .simultaneousGesture(
                                        TapGesture().onEnded {
                                            store.selectSession(row)
                                        }
                                    )
                                    .buttonStyle(.plain)

                                    if index < projectSessions.count - 1 {
                                        Rectangle()
                                            .fill(BeepTheme.hairline)
                                            .frame(height: 1)
                                    }
                                }
                            }
                            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
                        }
                    } else {
                        Text("No sessions in this project yet. Start one below.")
                            .font(BeepTheme.Typography.secondary)
                            .foregroundStyle(BeepTheme.muted)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(14)
                            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 12)
                .padding(.bottom, 108)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .safeAreaInset(edge: .bottom) {
            projectComposer
        }
        .navigationTitle(project.name)
        .navigationBarTitleDisplayMode(.inline)
    }

    private var projectHeaderCard: some View {
        HStack(spacing: 12) {
            ProjectFaceView(name: project.name, size: 32)

            VStack(alignment: .leading, spacing: 3) {
                Text(store.statusLine(forProject: project))
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.fg)

                if let path = project.localPath {
                    Text(path)
                        .font(BeepTheme.Typography.monoPath)
                        .foregroundStyle(BeepTheme.muted)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }

            Spacer(minLength: 0)
        }
        .padding(14)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)
    }

    private var projectComposer: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !store.models.isEmpty {
                Menu {
                    ForEach(store.models, id: \.choiceKey) { choice in
                        Button(choice.label) {
                            BeepHaptics.selectionChanged()
                            selectedModelKey = choice.choiceKey
                        }
                    }
                } label: {
                    HStack(spacing: 4) {
                        Text(currentModelChoice?.label ?? "Claude Sonnet 4.6")
                            .font(BeepTheme.Typography.caption)
                            .foregroundStyle(BeepTheme.muted)
                        Image(systemName: "chevron.up.chevron.down")
                            .font(.system(size: 9, weight: .medium))
                            .foregroundStyle(BeepTheme.dim)
                    }
                }
            }

            HStack(alignment: .bottom, spacing: 10) {
                TextField("New session in \(project.name)...", text: $newSessionPrompt, axis: .vertical)
                    .font(BeepTheme.Typography.body)
                    .foregroundStyle(BeepTheme.fg)
                    .lineLimit(1...4)
                    .focused($isComposerFocused)

                Button {
                    let trimmed = newSessionPrompt.trimmingCharacters(in: .whitespacesAndNewlines)
                    guard !trimmed.isEmpty else { return }
                    newSessionPrompt = ""
                    isComposerFocused = false
                    let choice = currentModelChoice
                    store.startSession(
                        projectId: project.id,
                        cwd: project.localPath,
                        agent: choice?.agent ?? "claude",
                        model: choice?.modelId,
                        prompt: trimmed
                    )
                } label: {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(canSend ? BeepTheme.frame : BeepTheme.dim)
                        .frame(width: 28, height: 28)
                        .background(canSend ? BeepTheme.fg : BeepTheme.activePill, in: Circle())
                }
                .buttonStyle(.plain)
                .disabled(!canSend)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 9)
        .calmCard(fill: BeepTheme.elevated, radius: BeepTheme.radiusLg, borderColor: BeepTheme.hairlineStrong)
        .padding(.horizontal, 16)
        .padding(.vertical, 8)
        .background(BeepTheme.frame.opacity(0.94))
    }

    private var canSend: Bool {
        !newSessionPrompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }
}
