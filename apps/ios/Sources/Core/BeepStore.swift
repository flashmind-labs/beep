import Foundation
import Observation

/// Top-level tab destinations in the iOS phone app.
public enum BeepRootTab: String, CaseIterable, Hashable, Sendable {
    case home
    case projects
    case machines
    case settings
}

/// Primary `@Observable` state container synchronizing `BeepCoreBackend` snapshots to SwiftUI.
@MainActor
@Observable
public final class BeepStore {
    // MARK: - Domain Snapshots

    public private(set) var meshBanner: MobileMeshBanner = .opening
    public private(set) var machines: [MobileMachine] = []
    public private(set) var projects: [MobileProject] = []
    public private(set) var sessions: [MobileSessionRow] = []
    public private(set) var openSession: MobileSessionDetail?
    public private(set) var openDiff: MobileWorktreeDiff?
    public private(set) var models: [MobileModelChoice] = []

    // MARK: - Transient UI State

    public var selectedTab: BeepRootTab = .home
    public var isPresentingPairingScanner: Bool = false
    public private(set) var latestNotice: String?
    public private(set) var latestError: String?

    /// Sessions snoozed via "Later" on Home B, keyed by `sessionKey` -> `updatedMs` at snooze time.
    private var deferredTimestamps: [String: Int64] = [:]

    // MARK: - User Preferences

    public var appearanceMode: BeepAppearanceMode {
        didSet {
            UserDefaults.standard.set(appearanceMode.rawValue, forKey: Self.appearanceKey)
        }
    }

    public var notificationsEnabled: Bool {
        didSet {
            UserDefaults.standard.set(notificationsEnabled, forKey: Self.notificationsKey)
        }
    }

    public var liveActivitiesEnabled: Bool {
        didSet {
            UserDefaults.standard.set(liveActivitiesEnabled, forKey: Self.liveActivityKey)
            syncLiveActivity()
        }
    }

    public var hapticsEnabled: Bool {
        didSet {
            BeepHaptics.isEnabled = hapticsEnabled
        }
    }

    // MARK: - Private Storage

    private static let appearanceKey = "com.flashmind.beep.appearanceMode"
    private static let notificationsKey = "com.flashmind.beep.notificationsEnabled"
    private static let liveActivityKey = "com.flashmind.beep.liveActivitiesEnabled"

    @ObservationIgnored
    private var backend: (any BeepCoreBackend)?

    // MARK: - Lifecycle

    public init(backend: (any BeepCoreBackend)? = nil) {
        let savedAppearance = UserDefaults.standard.string(forKey: Self.appearanceKey)
            .flatMap(BeepAppearanceMode.init(rawValue:)) ?? .dark
        self.appearanceMode = savedAppearance

        if UserDefaults.standard.object(forKey: Self.notificationsKey) == nil {
            self.notificationsEnabled = true
        } else {
            self.notificationsEnabled = UserDefaults.standard.bool(forKey: Self.notificationsKey)
        }

        if UserDefaults.standard.object(forKey: Self.liveActivityKey) == nil {
            self.liveActivitiesEnabled = true
        } else {
            self.liveActivitiesEnabled = UserDefaults.standard.bool(forKey: Self.liveActivityKey)
        }

        self.hapticsEnabled = BeepHaptics.isEnabled

        if let backend {
            self.backend = backend
            reloadAll()
        } else {
            let relay = MobileEventRelay { [weak self] event in
                Task { @MainActor [weak self] in
                    self?.handle(event: event)
                }
            }
            let resolved = BeepBackendFactory.makeDefault(listener: relay)
            self.backend = resolved
            reloadAll()
        }
    }

    public static func preview() -> BeepStore {
        BeepStore(backend: PreviewBeepBackend())
    }

    // MARK: - Derived Home B & Project Views

    /// Sessions requiring user attention that have not been snoozed since their last update.
    public var needsYouSessions: [MobileSessionRow] {
        sessions
            .filter { row in
                guard row.status == .needsYou || row.status == .failed else { return false }
                if let snoozedAt = deferredTimestamps[row.sessionKey], snoozedAt >= row.updatedMs {
                    return false
                }
                return true
            }
            .sorted { $0.updatedMs > $1.updatedMs }
    }

    /// Actively running sessions across all paired machines.
    public var workingSessions: [MobileSessionRow] {
        sessions
            .filter { $0.status == .working }
            .sorted { $0.updatedMs > $1.updatedMs }
    }

    /// Recently completed sessions not yet opened on this device.
    public var unreadFinishedSessions: [MobileSessionRow] {
        sessions
            .filter { $0.status == .unread }
            .sorted { $0.updatedMs > $1.updatedMs }
    }

    /// Count of online machines in the mesh.
    public var onlineMachineCount: Int {
        machines.filter(\.online).count
    }

    /// Projects sorted with active attention first, then active working, then alphabetical.
    public var sortedProjects: [MobileProject] {
        projects.sorted { lhs, rhs in
            if lhs.needsYouCount != rhs.needsYouCount {
                return lhs.needsYouCount > rhs.needsYouCount
            }
            if lhs.activeCount != rhs.activeCount {
                return lhs.activeCount > rhs.activeCount
            }
            return lhs.name.localizedCaseInsensitiveCompare(rhs.name) == .orderedAscending
        }
    }

    /// Sessions belonging to a specific project ordered by attention precedence then recency.
    public func sessions(forProject projectId: String) -> [MobileSessionRow] {
        sessions
            .filter { $0.projectId == projectId }
            .sorted { lhs, rhs in
                if lhs.status.sortRank != rhs.status.sortRank {
                    return lhs.status.sortRank < rhs.status.sortRank
                }
                return lhs.updatedMs > rhs.updatedMs
            }
    }

    /// Resolves the highest-precedence `MobileRowStatus` for a project summary row.
    public func status(forProject project: MobileProject) -> MobileRowStatus {
        if project.needsYouCount > 0 {
            return .needsYou
        }
        let projectSessions = sessions.filter { $0.projectId == project.id }
        if projectSessions.contains(where: { $0.status == .working }) || project.activeCount > 0 {
            return .working
        }
        if projectSessions.contains(where: { $0.status == .failed }) {
            return .failed
        }
        if projectSessions.contains(where: { $0.status == .unread }) {
            return .unread
        }
        return .idle
    }

    /// Plain Calm status sentence for a project ("1 needs you, 1 working" or folder path).
    public func statusLine(forProject project: MobileProject) -> String {
        let projectSessions = sessions.filter { $0.projectId == project.id }
        let needs = max(Int(project.needsYouCount), projectSessions.filter { $0.status == .needsYou }.count)
        let working = projectSessions.filter { $0.status == .working }.count
        let unread = projectSessions.filter { $0.status == .unread }.count

        var parts: [String] = []
        if needs > 0 { parts.append("\(needs) needs you") }
        if working > 0 { parts.append("\(working) working") }
        if unread > 0 { parts.append("\(unread) finished") }

        if !parts.isEmpty {
            return parts.joined(separator: ", ")
        }
        if let latest = projectSessions.max(by: { $0.updatedMs < $1.updatedMs }) {
            return "Updated \(latest.updatedLabel)"
        }
        return project.group ?? "Quiet"
    }

    /// Quick single-tap answer choices offered on Home B Needs You cards.
    public func quickAnswers(for row: MobileSessionRow) -> [String] {
        if row.status == .failed {
            return ["Retry last step", "Inspect logs"]
        }
        let question = (row.doing ?? row.title).lowercased()
        if question.contains("drop") || question.contains("migration") || question.contains("schema") {
            return ["Approve", "Keep legacy for one release"]
        }
        if question.contains("test") || question.contains("run") || question.contains("approve") {
            return ["Approve", "Skip for now"]
        }
        return ["Continue", "Explain options"]
    }

    // MARK: - Actions

    public func selectSession(_ row: MobileSessionRow) {
        selectSession(machineId: row.machineId, sessionId: row.id)
    }

    public func selectSession(machineId: String, sessionId: String) {
        BeepHaptics.selectionChanged()
        backend?.selectSession(machineId: machineId, sessionId: sessionId)
        sessions = backend?.sessions() ?? sessions
        openSession = backend?.openSession()
        openDiff = backend?.openDiff()
    }

    public func sendPrompt(machineId: String, sessionId: String, text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        BeepHaptics.lightTap()
        deferredTimestamps.removeValue(forKey: "\(machineId):\(sessionId)")
        backend?.sendPrompt(
            machineId: machineId,
            sessionId: sessionId,
            text: trimmed
        )
        refreshSessionsAndOpenDetail()
    }

    public func answerQuestion(questionId: String, answer: String) {
        guard let row = openSession?.row else { return }
        answerQuestion(
            machineId: row.machineId,
            sessionId: row.id,
            questionId: questionId,
            answer: answer
        )
    }

    public func answerQuestion(
        machineId: String,
        sessionId: String,
        questionId: String,
        answer: String
    ) {
        let trimmed = answer.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }

        BeepHaptics.mediumImpact()
        deferredTimestamps.removeValue(forKey: "\(machineId):\(sessionId)")
        backend?.answerQuestion(
            machineId: machineId,
            sessionId: sessionId,
            questionId: questionId,
            answer: trimmed
        )
        refreshSessionsAndOpenDetail()
    }

    public func answerNeedsYou(_ row: MobileSessionRow, answer: String) {
        if openSession?.row.sessionKey == row.sessionKey,
           let question = openSession?.pendingQuestion
        {
            let resolved = question.options.first(where: {
                $0.label.caseInsensitiveCompare(answer) == .orderedSame || $0.id == answer
            })?.id ?? answer
            answerQuestion(
                machineId: row.machineId,
                sessionId: row.id,
                questionId: question.id,
                answer: resolved
            )
            return
        }

        BeepHaptics.mediumImpact()
        sendPrompt(machineId: row.machineId, sessionId: row.id, text: answer)
    }

    public func deferSession(_ row: MobileSessionRow) {
        BeepHaptics.lightTap()
        deferredTimestamps[row.sessionKey] = row.updatedMs
    }

    public func startSession(
        machineId: String? = nil,
        projectId: String? = nil,
        cwd: String? = nil,
        agent: String = "claude",
        model: String? = nil,
        prompt: String
    ) {
        let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        _ = cwd

        let targetMachineId = machineId
            ?? machines.first(where: \.online)?.id
            ?? machines.first?.id
            ?? "macbook-01"

        BeepHaptics.mediumImpact()
        backend?.startSession(
            machineId: targetMachineId,
            projectId: projectId,
            agent: agent,
            model: model,
            prompt: trimmed
        )
        reloadAll()
    }

    public func pairWithQrTicket(_ ticket: String) {
        BeepHaptics.notify(.success)
        backend?.pairWithTicket(ticket)
        reloadAll()
    }

    public func dismissNotice() {
        latestNotice = nil
    }

    public func dismissError() {
        latestError = nil
    }

    public func reloadAll() {
        guard let backend else { return }
        meshBanner = backend.meshBanner()
        machines = backend.machines()
        projects = backend.projects()
        sessions = backend.sessions()
        openSession = backend.openSession()
        openDiff = backend.openDiff()
        models = backend.models()
        syncLiveActivity()
    }

    // MARK: - Event Handling

    private func handle(event: MobileAppEvent) {
        guard let backend else { return }

        switch event {
        case let .meshStatusChanged(banner):
            meshBanner = banner
        case .machinesChanged:
            machines = backend.machines()
        case .projectsChanged:
            projects = backend.projects()
        case .sessionsChanged:
            let previousNeedsCount = needsYouSessions.count
            sessions = backend.sessions()
            if needsYouSessions.count > previousNeedsCount {
                BeepHaptics.notify(.warning)
            }
            syncLiveActivity()
        case .transcriptUpdated:
            openSession = backend.openSession()
            sessions = backend.sessions()
        case .diffUpdated:
            openDiff = backend.openDiff()
        case let .notice(message):
            latestNotice = message
        case let .error(message):
            latestError = message
            BeepHaptics.notify(.error)
        }
    }

    private func refreshSessionsAndOpenDetail() {
        guard let backend else { return }
        sessions = backend.sessions()
        projects = backend.projects()
        openSession = backend.openSession()
        openDiff = backend.openDiff()
        syncLiveActivity()
    }

    private func syncLiveActivity() {
        guard liveActivitiesEnabled else {
            Task {
                await AgentLiveActivityCoordinator.shared.endAll()
            }
            return
        }

        let priorityRow = needsYouSessions.first ?? workingSessions.first
        Task {
            if let row = priorityRow {
                await AgentLiveActivityCoordinator.shared.sync(
                    sessionKey: row.sessionKey,
                    projectName: row.projectName ?? row.machineName,
                    machineName: row.machineName,
                    agent: row.agent,
                    headline: row.title,
                    detail: row.doing ?? row.updatedLabel,
                    state: row.status.indicatorState,
                    needsYouTotal: needsYouSessions.count,
                    workingTotal: workingSessions.count
                )
            } else {
                await AgentLiveActivityCoordinator.shared.endAll()
            }
        }
    }
}
