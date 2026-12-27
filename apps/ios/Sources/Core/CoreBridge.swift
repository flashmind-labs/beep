import Foundation

#if canImport(beep_mobile_ffiFFI)
import beep_mobile_ffiFFI
#endif

// MARK: - UniFFI Contract Fallback (active before scripts/ios-ffi.sh generates apps/ios/Generated)

#if !canImport(beep_mobile_ffiFFI)

/// Errors thrown when initializing `BeepMobileCore`.
public enum MobileError: Error, Sendable, Equatable, Hashable, LocalizedError {
    case InvalidDataDir(message: String)
    case RuntimeInit(message: String)
    case ControllerInit(message: String)

    public var errorDescription: String? {
        String(reflecting: self)
    }
}

/// Single-slot row status indicator state (`NeedsYou > Working > Failed > Unread > Idle`).
public enum MobileRowStatus: Sendable, Equatable, Hashable {
    case needsYou
    case working
    case failed
    case unread
    case idle
}

/// Connectivity status of the iroh mesh.
public enum MobileMeshBanner: Sendable, Equatable, Hashable {
    case opening
    case ready(machineName: String, onlineMachines: UInt32)
    case unpaired
    case failed(reason: String)
}

/// Paired machine summary in the mesh.
public struct MobileMachine: Sendable, Equatable, Hashable {
    public var id: String
    public var name: String
    public var online: Bool
    public var isLocal: Bool
    public var runningSessions: UInt32

    public init(
        id: String,
        name: String,
        online: Bool,
        isLocal: Bool,
        runningSessions: UInt32
    ) {
        self.id = id
        self.name = name
        self.online = online
        self.isLocal = isLocal
        self.runningSessions = runningSessions
    }
}

/// Project summary displayed on Home and Projects tabs.
public struct MobileProject: Sendable, Equatable, Hashable {
    public var id: String
    public var name: String
    public var localPath: String?
    public var group: String?
    public var activeCount: UInt32
    public var needsYouCount: UInt32

    public init(
        id: String,
        name: String,
        localPath: String?,
        group: String?,
        activeCount: UInt32,
        needsYouCount: UInt32
    ) {
        self.id = id
        self.name = name
        self.localPath = localPath
        self.group = group
        self.activeCount = activeCount
        self.needsYouCount = needsYouCount
    }
}

/// Session summary row in Home or project lists.
public struct MobileSessionRow: Sendable, Equatable, Hashable {
    public var id: String
    public var machineId: String
    public var machineName: String
    public var projectId: String?
    public var projectName: String?
    public var parentId: String?
    public var title: String
    public var agent: String
    public var model: String?
    public var status: MobileRowStatus
    public var doing: String?
    public var updatedLabel: String
    public var updatedMs: Int64
    public var changedFiles: UInt32
    public var cwd: String?
    public var branch: String?

    public init(
        id: String,
        machineId: String,
        machineName: String,
        projectId: String?,
        projectName: String?,
        parentId: String?,
        title: String,
        agent: String,
        model: String?,
        status: MobileRowStatus,
        doing: String?,
        updatedLabel: String,
        updatedMs: Int64,
        changedFiles: UInt32,
        cwd: String?,
        branch: String?
    ) {
        self.id = id
        self.machineId = machineId
        self.machineName = machineName
        self.projectId = projectId
        self.projectName = projectName
        self.parentId = parentId
        self.title = title
        self.agent = agent
        self.model = model
        self.status = status
        self.doing = doing
        self.updatedLabel = updatedLabel
        self.updatedMs = updatedMs
        self.changedFiles = changedFiles
        self.cwd = cwd
        self.branch = branch
    }
}

/// Quiet single-line tool execution step inside an assistant turn.
public struct MobileToolStep: Sendable, Equatable, Hashable {
    public var id: String
    public var label: String
    public var detail: String?
    public var running: Bool
    public var failed: Bool

    public init(
        id: String,
        label: String,
        detail: String?,
        running: Bool,
        failed: Bool
    ) {
        self.id = id
        self.label = label
        self.detail = detail
        self.running = running
        self.failed = failed
    }
}

/// Checklist state in the collapsible todo bar above the composer.
public enum MobileTodoStatus: Sendable, Equatable, Hashable {
    case pending
    case inProgress
    case completed
}

/// One checklist item in the session's collapsible todo bar.
public struct MobileTodoItem: Sendable, Equatable, Hashable {
    public var text: String
    public var status: MobileTodoStatus

    public init(text: String, status: MobileTodoStatus) {
        self.text = text
        self.status = status
    }
}

/// Discriminator for a rendered transcript entry.
public enum MobileChatEntryKind: Sendable, Equatable, Hashable {
    case user
    case assistant(agent: String, model: String?, tools: [MobileToolStep])
    case systemNote
    case error
}

/// One rendered message block inside an open session transcript.
public struct MobileChatEntry: Sendable, Equatable, Hashable {
    public var id: String
    public var kind: MobileChatEntryKind
    public var markdown: String
    public var timestampLabel: String?

    public init(
        id: String,
        kind: MobileChatEntryKind,
        markdown: String,
        timestampLabel: String?
    ) {
        self.id = id
        self.kind = kind
        self.markdown = markdown
        self.timestampLabel = timestampLabel
    }
}

/// Loading lifecycle for the open session transcript.
public enum MobileTranscriptLoad: Sendable, Equatable, Hashable {
    case idle
    case loading
    case loaded
    case failed(reason: String)
}

/// One selectable choice presented for a `MobilePendingQuestion`.
public struct MobileQuestionOption: Sendable, Equatable, Hashable {
    public var id: String
    public var label: String
    public var description: String?

    public init(id: String, label: String, description: String? = nil) {
        self.id = id
        self.label = label
        self.description = description
    }
}

/// Open permission approval or clarifying question waiting for user input on a session.
public struct MobilePendingQuestion: Sendable, Equatable, Hashable {
    public var id: String
    public var text: String
    public var detail: String?
    public var options: [MobileQuestionOption]
    public var allowFreeText: Bool

    public init(
        id: String,
        text: String,
        detail: String? = nil,
        options: [MobileQuestionOption] = [],
        allowFreeText: Bool = true
    ) {
        self.id = id
        self.text = text
        self.detail = detail
        self.options = options
        self.allowFreeText = allowFreeText
    }
}

/// Full open session snapshot.
public struct MobileSessionDetail: Sendable, Equatable, Hashable {
    public var row: MobileSessionRow
    public var entries: [MobileChatEntry]
    public var todos: [MobileTodoItem]
    public var load: MobileTranscriptLoad
    public var canReply: Bool
    public var pendingQuestion: MobilePendingQuestion?

    public init(
        row: MobileSessionRow,
        entries: [MobileChatEntry],
        todos: [MobileTodoItem],
        load: MobileTranscriptLoad,
        canReply: Bool,
        pendingQuestion: MobilePendingQuestion? = nil
    ) {
        self.row = row
        self.entries = entries
        self.todos = todos
        self.load = load
        self.canReply = canReply
        self.pendingQuestion = pendingQuestion
    }
}

/// Model option offered in the composer or new-session picker.
public struct MobileModelChoice: Sendable, Equatable, Hashable {
    public var agent: String
    public var modelId: String
    public var label: String

    public init(agent: String, modelId: String, label: String) {
        self.agent = agent
        self.modelId = modelId
        self.label = label
    }
}

/// Unified diff line category.
public enum MobileDiffLineKind: Sendable, Equatable, Hashable {
    case context
    case added
    case removed
    case hunkHeader
}

/// Single line inside a unified diff file.
public struct MobileDiffLine: Sendable, Equatable, Hashable {
    public var kind: MobileDiffLineKind
    public var oldLine: UInt32?
    public var newLine: UInt32?
    public var text: String

    public init(
        kind: MobileDiffLineKind,
        oldLine: UInt32?,
        newLine: UInt32?,
        text: String
    ) {
        self.kind = kind
        self.oldLine = oldLine
        self.newLine = newLine
        self.text = text
    }
}

/// Per-file diff with `+additions -deletions` counts and parsed lines.
public struct MobileDiffFile: Sendable, Equatable, Hashable {
    public var path: String
    public var additions: UInt32
    public var deletions: UInt32
    public var lines: [MobileDiffLine]

    public init(
        path: String,
        additions: UInt32,
        deletions: UInt32,
        lines: [MobileDiffLine]
    ) {
        self.path = path
        self.additions = additions
        self.deletions = deletions
        self.lines = lines
    }
}

/// Full worktree diff snapshot for an open session.
public struct MobileWorktreeDiff: Sendable, Equatable, Hashable {
    public var branch: String?
    public var files: [MobileDiffFile]
    public var totalAdditions: UInt32
    public var totalDeletions: UInt32

    public init(
        branch: String?,
        files: [MobileDiffFile],
        totalAdditions: UInt32,
        totalDeletions: UInt32
    ) {
        self.branch = branch
        self.files = files
        self.totalAdditions = totalAdditions
        self.totalDeletions = totalDeletions
    }
}

/// Push event emitted by `BeepMobileCore` when underlying mesh or transcript state changes.
public enum MobileAppEvent: Sendable, Equatable, Hashable {
    case meshStatusChanged(banner: MobileMeshBanner)
    case projectsChanged
    case sessionsChanged
    case machinesChanged
    case transcriptUpdated(machineId: String, sessionId: String)
    case diffUpdated(machineId: String, sessionId: String)
    case notice(message: String)
    case error(message: String)
}

/// Callback listener registered with `BeepMobileCore`.
public protocol MobileUiListener: AnyObject, Sendable {
    func onEvent(event: MobileAppEvent)
}

#endif

// MARK: - Shared Model Identifiable & Convenience Extensions

extension MobileMachine: Identifiable {}
extension MobileProject: Identifiable {}
extension MobileToolStep: Identifiable {}
extension MobileChatEntry: Identifiable {}
extension MobileQuestionOption: Identifiable {}
extension MobilePendingQuestion: Identifiable {}

extension MobileSessionRow {
    /// Composite key unique across paired machines.
    public var sessionKey: String {
        "\(machineId):\(id)"
    }
}

extension MobileModelChoice {
    public var choiceKey: String {
        "\(agent):\(modelId)"
    }
}

extension StatusIndicator {
    public init(status: MobileRowStatus) {
        self.init(state: status.indicatorState)
    }
}

extension MobileRowStatus {
    public var indicatorState: BeepIndicatorState {
        switch self {
        case .needsYou: .needsYou
        case .working: .working
        case .failed: .failed
        case .unread: .unread
        case .idle: .idle
        }
    }

    public var attentionLabel: String? {
        switch self {
        case .needsYou: "Needs you"
        case .failed: "Failed"
        case .working, .unread, .idle: nil
        }
    }

    public var sortRank: Int {
        switch self {
        case .needsYou: 0
        case .working: 1
        case .failed: 2
        case .unread: 3
        case .idle: 4
        }
    }
}

// MARK: - Event Relay

/// Thread-safe `MobileUiListener` forwarding background Rust FFI pushes to Swift closures.
public final class MobileEventRelay: MobileUiListener, Sendable {
    private let handler: @Sendable (MobileAppEvent) -> Void

    public init(handler: @escaping @Sendable (MobileAppEvent) -> Void) {
        self.handler = handler
    }

    public func onEvent(event: MobileAppEvent) {
        handler(event)
    }
}

// MARK: - Backend Protocol

/// Protocol matching `BeepMobileCore` methods in `crates/mobile-ffi` so live UniFFI
/// and offline SwiftUI Previews share one reactive store.
public protocol BeepCoreBackend: AnyObject, Sendable {
    func meshBanner() -> MobileMeshBanner
    func machines() -> [MobileMachine]
    func projects() -> [MobileProject]
    func sessions() -> [MobileSessionRow]
    func openSession() -> MobileSessionDetail?
    func openDiff() -> MobileWorktreeDiff?
    func models() -> [MobileModelChoice]
    func selectSession(machineId: String, sessionId: String)
    func sendPrompt(machineId: String, sessionId: String, text: String)
    func answerQuestion(machineId: String, sessionId: String, questionId: String, answer: String)
    func startSession(
        machineId: String,
        projectId: String?,
        agent: String,
        model: String?,
        prompt: String
    )
    func parseOpenuiJson(raw: String) -> String?
    func pairWithTicket(_ ticket: String)
}

// MARK: - Live UniFFI Adapter

#if canImport(beep_mobile_ffiFFI)

/// Production adapter backed by `crates/mobile-ffi` (`BeepMobileCore`).
public final class LiveBeepCoreBackend: BeepCoreBackend, @unchecked Sendable {
    private let core: BeepMobileCore
    private let listener: MobileEventRelay

    public init(dataDirectory: URL, offlinePreview: Bool = false, listener: MobileEventRelay) throws {
        self.listener = listener
        let dirPath = dataDirectory.path(percentEncoded: false)
        if offlinePreview {
            self.core = try BeepMobileCore.startOfflinePreview(
                dataDir: dirPath,
                listener: listener
            )
        } else {
            self.core = try BeepMobileCore.start(
                dataDir: dirPath,
                listener: listener
            )
        }
    }

    public func meshBanner() -> MobileMeshBanner {
        core.meshBanner()
    }

    public func machines() -> [MobileMachine] {
        core.machines()
    }

    public func projects() -> [MobileProject] {
        core.projects()
    }

    public func sessions() -> [MobileSessionRow] {
        core.sessions()
    }

    public func openSession() -> MobileSessionDetail? {
        core.openSession()
    }

    public func openDiff() -> MobileWorktreeDiff? {
        core.openDiff()
    }

    public func models() -> [MobileModelChoice] {
        core.models()
    }

    public func selectSession(machineId: String, sessionId: String) {
        core.selectSession(machineId: machineId, sessionId: sessionId)
    }

    public func sendPrompt(machineId: String, sessionId: String, text: String) {
        core.sendPrompt(machineId: machineId, sessionId: sessionId, text: text)
    }

    public func answerQuestion(
        machineId: String,
        sessionId: String,
        questionId: String,
        answer: String
    ) {
        core.answerQuestion(
            machineId: machineId,
            sessionId: sessionId,
            questionId: questionId,
            answer: answer
        )
    }

    public func startSession(
        machineId: String,
        projectId: String?,
        agent: String,
        model: String?,
        prompt: String
    ) {
        core.startSession(
            machineId: machineId,
            projectId: projectId,
            agent: agent,
            model: model,
            prompt: prompt
        )
    }

    public func parseOpenuiJson(raw: String) -> String? {
        core.parseOpenuiJson(raw: raw)
    }

    public func pairWithTicket(_ ticket: String) {
        listener.onEvent(
            event: .notice(message: "Joining mesh with desktop pairing ticket...")
        )
    }
}

#endif

// MARK: - Factory

public enum BeepBackendFactory {
    public static var isRunningForPreviews: Bool {
        ProcessInfo.processInfo.environment["XCODE_RUNNING_FOR_PREVIEWS"] == "1"
            || ProcessInfo.processInfo.arguments.contains("--offline-preview")
    }

    public static func makeDefault(listener: MobileEventRelay) -> any BeepCoreBackend {
        if isRunningForPreviews {
            return PreviewBeepBackend(listener: listener)
        }

        #if canImport(beep_mobile_ffiFFI)
        let baseDir = FileManager.default.urls(
            for: .applicationSupportDirectory,
            in: .userDomainMask
        ).first ?? URL.temporaryDirectory
        let dataDir = baseDir.appending(path: "com.flashmind.beep", directoryHint: .isDirectory)
        do {
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            return try LiveBeepCoreBackend(dataDirectory: dataDir, listener: listener)
        } catch {
            listener.onEvent(event: .error(message: "Core boot fallback: \(error.localizedDescription)"))
            return PreviewBeepBackend(listener: listener)
        }
        #else
        return PreviewBeepBackend(listener: listener)
        #endif
    }
}

// MARK: - Offline Preview Backend

/// Interactive in-memory backend so Xcode Previews, UI tests, and simulator builds run
/// immediately before `scripts/ios-ffi.sh` builds `BeepCore.xcframework`.
public final class PreviewBeepBackend: BeepCoreBackend, @unchecked Sendable {
    private struct State {
        var banner: MobileMeshBanner
        var machines: [MobileMachine]
        var projects: [MobileProject]
        var sessions: [MobileSessionRow]
        var openSessionKey: String?
        var transcripts: [String: ([MobileChatEntry], [MobileTodoItem])]
        var pendingQuestions: [String: MobilePendingQuestion]
        var diffs: [String: MobileWorktreeDiff]
        var models: [MobileModelChoice]
        var counter: Int = 500
    }

    private let lock = NSLock()
    private var state: State
    private let listener: MobileEventRelay?

    public init(listener: MobileEventRelay? = nil) {
        self.listener = listener
        self.state = Self.makeSeedState()
    }

    public func meshBanner() -> MobileMeshBanner {
        withLock { $0.banner }
    }

    public func machines() -> [MobileMachine] {
        withLock { $0.machines }
    }

    public func projects() -> [MobileProject] {
        withLock { $0.projects }
    }

    public func sessions() -> [MobileSessionRow] {
        withLock { $0.sessions }
    }

    public func openSession() -> MobileSessionDetail? {
        withLock { (s) -> MobileSessionDetail? in
            guard let key = s.openSessionKey,
                  let row = s.sessions.first(where: { $0.sessionKey == key })
            else {
                return nil
            }
            let pair = s.transcripts[key] ?? ([], [])
            return MobileSessionDetail(
                row: row,
                entries: pair.0,
                todos: pair.1,
                load: .loaded,
                canReply: true,
                pendingQuestion: s.pendingQuestions[key]
            )
        }
    }

    public func openDiff() -> MobileWorktreeDiff? {
        withLock { (s) -> MobileWorktreeDiff? in
            guard let key = s.openSessionKey else { return nil }
            return s.diffs[key]
        }
    }

    public func models() -> [MobileModelChoice] {
        withLock { $0.models }
    }

    public func selectSession(machineId: String, sessionId: String) {
        let key = "\(machineId):\(sessionId)"
        var statusChanged = false

        withLock { s in
            s.openSessionKey = key
            if let idx = s.sessions.firstIndex(where: { $0.sessionKey == key }),
               s.sessions[idx].status == .unread
            {
                s.sessions[idx].status = .idle
                statusChanged = true
            }
        }

        if statusChanged {
            listener?.onEvent(event: .sessionsChanged)
        }
        listener?.onEvent(event: .transcriptUpdated(machineId: machineId, sessionId: sessionId))
        listener?.onEvent(event: .diffUpdated(machineId: machineId, sessionId: sessionId))
    }

    public func sendPrompt(machineId: String, sessionId: String, text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            listener?.onEvent(event: .error(message: "Prompt cannot be empty."))
            return
        }

        let key = "\(machineId):\(sessionId)"
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)

        withLock { s in
            s.counter += 1
            let userEntry = MobileChatEntry(
                id: "entry-\(s.counter)",
                kind: .user,
                markdown: trimmed,
                timestampLabel: "just now"
            )

            var pair = s.transcripts[key] ?? ([], [])
            pair.0.append(userEntry)

            s.counter += 1
            let agentName = s.sessions.first(where: { $0.sessionKey == key })?.agent ?? "claude"
            let modelName = s.sessions.first(where: { $0.sessionKey == key })?.model
            let replyEntry = MobileChatEntry(
                id: "entry-\(s.counter)",
                kind: .assistant(
                    agent: agentName,
                    model: modelName,
                    tools: [
                        MobileToolStep(
                            id: "tool-\(s.counter)",
                            label: "Running follow-up step",
                            detail: trimmed,
                            running: true,
                            failed: false
                        )
                    ]
                ),
                markdown: "Received: `\(trimmed)`. Executing on remote worktree.",
                timestampLabel: "just now"
            )
            pair.0.append(replyEntry)
            s.transcripts[key] = pair
            s.pendingQuestions.removeValue(forKey: key)

            if let idx = s.sessions.firstIndex(where: { $0.sessionKey == key }) {
                s.sessions[idx].status = .working
                s.sessions[idx].doing = "Executing follow-up"
                s.sessions[idx].updatedLabel = "just now"
                s.sessions[idx].updatedMs = nowMs
            }

            Self.recomputeProjectCounts(&s)
        }

        listener?.onEvent(event: .sessionsChanged)
        listener?.onEvent(event: .projectsChanged)
        listener?.onEvent(
            event: .transcriptUpdated(machineId: machineId, sessionId: sessionId)
        )
    }

    public func answerQuestion(
        machineId: String,
        sessionId: String,
        questionId: String,
        answer: String
    ) {
        let trimmed = answer.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            listener?.onEvent(event: .error(message: "Answer cannot be empty."))
            return
        }

        let key = "\(machineId):\(sessionId)"
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        var mismatchError: String?

        withLock { s in
            if let active = s.pendingQuestions[key],
               !questionId.isEmpty,
               active.id != questionId
            {
                mismatchError = "Question is no longer active."
                return
            }

            s.pendingQuestions.removeValue(forKey: key)
            s.counter += 1
            var pair = s.transcripts[key] ?? ([], [])
            pair.0.append(
                MobileChatEntry(
                    id: "entry-\(s.counter)",
                    kind: .systemNote,
                    markdown: "Answered: \(trimmed)",
                    timestampLabel: "just now"
                )
            )
            s.transcripts[key] = pair

            if let idx = s.sessions.firstIndex(where: { $0.sessionKey == key }) {
                s.sessions[idx].status = .working
                s.sessions[idx].doing = "Continuing after approval"
                s.sessions[idx].updatedLabel = "just now"
                s.sessions[idx].updatedMs = nowMs
            }

            Self.recomputeProjectCounts(&s)
        }

        if let mismatchError {
            listener?.onEvent(event: .error(message: mismatchError))
            return
        }

        listener?.onEvent(event: .sessionsChanged)
        listener?.onEvent(event: .projectsChanged)
        listener?.onEvent(
            event: .transcriptUpdated(machineId: machineId, sessionId: sessionId)
        )
    }

    public func startSession(
        machineId: String,
        projectId: String?,
        agent: String,
        model: String?,
        prompt: String
    ) {
        let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            listener?.onEvent(event: .error(message: "Prompt cannot be empty."))
            return
        }

        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)
        var newSessionId = ""

        withLock { s in
            s.counter += 1
            newSessionId = "sess-\(s.counter)"
            let machineName = s.machines.first(where: { $0.id == machineId })?.name ?? "build-box"
            let project = s.projects.first(where: { $0.id == projectId })
            let headline = String(trimmed.prefix(56))

            let row = MobileSessionRow(
                id: newSessionId,
                machineId: machineId,
                machineName: machineName,
                projectId: project?.id,
                projectName: project?.name,
                parentId: nil,
                title: headline,
                agent: agent.isEmpty ? "claude" : agent,
                model: model,
                status: .working,
                doing: "Inspecting workspace",
                updatedLabel: "just now",
                updatedMs: nowMs,
                changedFiles: 0,
                cwd: project?.localPath,
                branch: "main"
            )

            s.sessions.insert(row, at: 0)
            let key = row.sessionKey
            s.openSessionKey = key
            s.transcripts[key] = (
                [
                    MobileChatEntry(
                        id: "entry-\(s.counter)-u",
                        kind: .user,
                        markdown: trimmed,
                        timestampLabel: "just now"
                    ),
                    MobileChatEntry(
                        id: "entry-\(s.counter)-a",
                        kind: .assistant(
                            agent: row.agent,
                            model: row.model,
                            tools: [
                                MobileToolStep(
                                    id: "tool-\(s.counter)-1",
                                    label: "List workspace files",
                                    detail: row.cwd,
                                    running: true,
                                    failed: false
                                )
                            ]
                        ),
                        markdown: "Starting session on `\(machineName)`.",
                        timestampLabel: "just now"
                    )
                ],
                [
                    MobileTodoItem(text: "Inspect repository files", status: .inProgress),
                    MobileTodoItem(text: "Apply requested changes", status: .pending)
                ]
            )
            Self.recomputeProjectCounts(&s)
        }

        listener?.onEvent(event: .sessionsChanged)
        listener?.onEvent(event: .projectsChanged)
        listener?.onEvent(
            event: .transcriptUpdated(machineId: machineId, sessionId: newSessionId)
        )
    }

    public func parseOpenuiJson(raw: String) -> String? {
        nil
    }

    public func pairWithTicket(_ ticket: String) {
        let trimmed = ticket.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            listener?.onEvent(event: .error(message: "Scanned pairing code was empty."))
            return
        }

        var updatedBanner: MobileMeshBanner = .unpaired
        withLock { s in
            if let offlineIndex = s.machines.firstIndex(where: { !$0.online }) {
                s.machines[offlineIndex].online = true
            } else {
                s.counter += 1
                s.machines.append(
                    MobileMachine(
                        id: "workstation-\(s.counter)",
                        name: "studio-mac",
                        online: true,
                        isLocal: false,
                        runningSessions: 0
                    )
                )
            }
            let onlineCount = UInt32(s.machines.filter(\.online).count)
            s.banner = .ready(machineName: "macbook", onlineMachines: onlineCount)
            updatedBanner = s.banner
        }

        listener?.onEvent(event: .meshStatusChanged(banner: updatedBanner))
        listener?.onEvent(event: .machinesChanged)
        listener?.onEvent(event: .notice(message: "Paired with desktop ticket."))
    }

    private func withLock<T>(_ body: (inout State) -> T) -> T {
        lock.lock()
        defer { lock.unlock() }
        return body(&state)
    }

    private static func recomputeProjectCounts(_ state: inout State) {
        for idx in state.projects.indices {
            let pid = state.projects[idx].id
            let matching = state.sessions.filter { $0.projectId == pid }
            state.projects[idx].activeCount = UInt32(
                matching.filter { $0.status == .working || $0.status == .needsYou }.count
            )
            state.projects[idx].needsYouCount = UInt32(
                matching.filter { $0.status == .needsYou }.count
            )
        }
    }

    private static func makeSeedState() -> State {
        let nowMs = Int64(Date().timeIntervalSince1970 * 1000)

        let machines: [MobileMachine] = [
            MobileMachine(
                id: "macbook-01",
                name: "macbook",
                online: true,
                isLocal: false,
                runningSessions: 2
            ),
            MobileMachine(
                id: "build-box-01",
                name: "build-box",
                online: true,
                isLocal: false,
                runningSessions: 1
            ),
            MobileMachine(
                id: "gpu-box-01",
                name: "gpu-box",
                online: false,
                isLocal: false,
                runningSessions: 0
            )
        ]

        let projects: [MobileProject] = [
            MobileProject(
                id: "proj-widget",
                name: "acme/widget",
                localPath: "/srv/project/widget",
                group: "Core",
                activeCount: 2,
                needsYouCount: 1
            ),
            MobileProject(
                id: "proj-mobile",
                name: "acme/mobile",
                localPath: "/srv/project/mobile",
                group: "Apps",
                activeCount: 1,
                needsYouCount: 0
            ),
            MobileProject(
                id: "proj-docs",
                name: "acme/docs",
                localPath: "/srv/project/docs",
                group: "Core",
                activeCount: 0,
                needsYouCount: 0
            )
        ]

        let sNeedsYou = MobileSessionRow(
            id: "sess-101",
            machineId: "macbook-01",
            machineName: "macbook",
            projectId: "proj-widget",
            projectName: "acme/widget",
            parentId: nil,
            title: "Approve schema migration before integration run",
            agent: "codex",
            model: "gpt-5.4",
            status: .needsYou,
            doing: "Drop legacy index idx_sessions_old on staging?",
            updatedLabel: "2m ago",
            updatedMs: nowMs - 120_000,
            changedFiles: 2,
            cwd: "/srv/project/widget",
            branch: "fix/schema-index"
        )

        let sWorking = MobileSessionRow(
            id: "sess-102",
            machineId: "macbook-01",
            machineName: "macbook",
            projectId: "proj-widget",
            projectName: "acme/widget",
            parentId: nil,
            title: "Implement unified diff parser with hunk line counters",
            agent: "claude",
            model: "claude-sonnet-4-6",
            status: .working,
            doing: "cargo test -p acme-diff",
            updatedLabel: "just now",
            updatedMs: nowMs - 15_000,
            changedFiles: 2,
            cwd: "/srv/project/widget",
            branch: "feat/diff-pane"
        )

        let sWorkingMobile = MobileSessionRow(
            id: "sess-201",
            machineId: "build-box-01",
            machineName: "build-box",
            projectId: "proj-mobile",
            projectName: "acme/mobile",
            parentId: nil,
            title: "Generate UniFFI XCFramework slices for simulator and device",
            agent: "claude",
            model: "claude-opus-4-6",
            status: .working,
            doing: "xcodebuild -create-xcframework",
            updatedLabel: "1m ago",
            updatedMs: nowMs - 60_000,
            changedFiles: 1,
            cwd: "/srv/project/mobile",
            branch: "feat/native-ios"
        )

        let sUnread = MobileSessionRow(
            id: "sess-301",
            machineId: "build-box-01",
            machineName: "build-box",
            projectId: "proj-docs",
            projectName: "acme/docs",
            parentId: nil,
            title: "Release readiness verification passed",
            agent: "claude",
            model: "claude-sonnet-4-6",
            status: .unread,
            doing: nil,
            updatedLabel: "11m ago",
            updatedMs: nowMs - 660_000,
            changedFiles: 3,
            cwd: "/srv/project/docs",
            branch: "release/0.4"
        )

        let sIdle = MobileSessionRow(
            id: "sess-302",
            machineId: "macbook-01",
            machineName: "macbook",
            projectId: "proj-docs",
            projectName: "acme/docs",
            parentId: nil,
            title: "Trim cold start allocations on mesh boot",
            agent: "flsh",
            model: "claude-sonnet-4-6",
            status: .idle,
            doing: nil,
            updatedLabel: "3h ago",
            updatedMs: nowMs - 10_800_000,
            changedFiles: 0,
            cwd: "/srv/project/docs",
            branch: "main"
        )

        let openUiSample = """
        All integration checks completed cleanly. Summary below:

        ```openui
        root = Stack([head, stats, checks, callout, acts])
        head = Heading("Release 0.4.0 verification", "3 targets checked")
        stats = Grid([st1, st2])
        st1 = Stat("Unit tests", "248 / 248", "0 flakes", "ok")
        st2 = Stat("Cold start", "38 ms", "down from 94 ms", "ok")
        checks = List([r1, r2, r3])
        r1 = Row("beep-controller", "cargo test --lib", "pass", "ok")
        r2 = Row("beep-mobile-ffi", "uniffi-bindgen swift", "pass", "ok")
        r3 = Row("ios-simulator", "UI smoke check", "ready", "warn")
        callout = Callout("info", "Staging migration script is dry-run verified and safe to tag.", "Release note")
        acts = Actions([b1, b2])
        b1 = Button("Tag 0.4.0 candidate", @ToAssistant("Create and verify the v0.4.0 release tag notes."), "primary")
        b2 = Button("Re-run benchmarks", @ToAssistant("Run the cold-start benchmark suite once more."), "secondary")
        ```
        """

        let codeBlockSample = """
        Tracked old and new line counters across unified hunks without extra intermediate buffers:

        ```rust
        pub fn next_line(old_ln: u32, new_ln: u32, prefix: char) -> (u32, u32) {
            match prefix {
                '+' => (old_ln, new_ln.saturating_add(1)),
                '-' => (old_ln.saturating_add(1), new_ln),
                _ => (old_ln.saturating_add(1), new_ln.saturating_add(1)),
            }
        }
        ```

        Running `cargo test -p acme-diff` now to confirm edge cases on empty files.
        """

        var transcripts: [String: ([MobileChatEntry], [MobileTodoItem])] = [:]

        transcripts[sNeedsYou.sessionKey] = (
            [
                MobileChatEntry(
                    id: "ny-1",
                    kind: .user,
                    markdown: "Prepare the session index migration and verify against staging.",
                    timestampLabel: "09:38"
                ),
                MobileChatEntry(
                    id: "ny-2",
                    kind: .assistant(
                        agent: "codex",
                        model: "gpt-5.4",
                        tools: [
                            MobileToolStep(
                                id: "ny-t1",
                                label: "Read migrations/0014_session_idx.sql",
                                detail: "lines 1..48",
                                running: false,
                                failed: false
                            ),
                            MobileToolStep(
                                id: "ny-t2",
                                label: "Explain query plan on staging replica",
                                detail: "0.4 ms index scan",
                                running: false,
                                failed: false
                            )
                        ]
                    ),
                    markdown: "The new covering index is active. Should I drop legacy index `idx_sessions_old` before running the integration suite, or keep both for one release?",
                    timestampLabel: "09:40"
                )
            ],
            [
                MobileTodoItem(text: "Create covering index concurrently", status: .completed),
                MobileTodoItem(text: "Confirm whether to drop idx_sessions_old", status: .inProgress),
                MobileTodoItem(text: "Run staging integration tests", status: .pending)
            ]
        )

        transcripts[sWorking.sessionKey] = (
            [
                MobileChatEntry(
                    id: "wk-1",
                    kind: .user,
                    markdown: "Add hunk line numbers to the unified diff parser and keep memory flat.",
                    timestampLabel: "09:41"
                ),
                MobileChatEntry(
                    id: "wk-2",
                    kind: .assistant(
                        agent: "claude",
                        model: "claude-sonnet-4-6",
                        tools: [
                            MobileToolStep(
                                id: "wk-t1",
                                label: "Read src/diff.rs",
                                detail: "lines 1..157",
                                running: false,
                                failed: false
                            ),
                            MobileToolStep(
                                id: "wk-t2",
                                label: "Edit src/diff.rs",
                                detail: "+18 -4",
                                running: false,
                                failed: false
                            ),
                            MobileToolStep(
                                id: "wk-t3",
                                label: "cargo test -p acme-diff",
                                detail: "12 tests running",
                                running: true,
                                failed: false
                            )
                        ]
                    ),
                    markdown: codeBlockSample,
                    timestampLabel: "09:42"
                )
            ],
            [
                MobileTodoItem(text: "Parse @@ hunk headers into line counters", status: .completed),
                MobileTodoItem(text: "Preserve file header +N -M totals", status: .completed),
                MobileTodoItem(text: "Verify unit tests on multi-file patches", status: .inProgress)
            ]
        )

        transcripts[sWorkingMobile.sessionKey] = (
            [
                MobileChatEntry(
                    id: "mb-1",
                    kind: .user,
                    markdown: "Package arm64 device and simulator slices into BeepCore.xcframework.",
                    timestampLabel: "09:39"
                ),
                MobileChatEntry(
                    id: "mb-2",
                    kind: .assistant(
                        agent: "claude",
                        model: "claude-opus-4-6",
                        tools: [
                            MobileToolStep(
                                id: "mb-t1",
                                label: "cargo build --target aarch64-apple-ios",
                                detail: "release",
                                running: false,
                                failed: false
                            ),
                            MobileToolStep(
                                id: "mb-t2",
                                label: "xcodebuild -create-xcframework",
                                detail: "Frameworks/BeepCore.xcframework",
                                running: true,
                                failed: false
                            )
                        ]
                    ),
                    markdown: "Device and simulator static archives compiled cleanly. Bundling headers and modulemap into `BeepCore.xcframework`.",
                    timestampLabel: "09:42"
                )
            ],
            [
                MobileTodoItem(text: "Build aarch64-apple-ios staticlib", status: .completed),
                MobileTodoItem(text: "Build aarch64-apple-ios-sim staticlib", status: .completed),
                MobileTodoItem(text: "Assemble BeepCore.xcframework", status: .inProgress)
            ]
        )

        transcripts[sUnread.sessionKey] = (
            [
                MobileChatEntry(
                    id: "un-1",
                    kind: .user,
                    markdown: "Verify release readiness across app, FFI, and simulator checks.",
                    timestampLabel: "09:28"
                ),
                MobileChatEntry(
                    id: "un-2",
                    kind: .assistant(
                        agent: "claude",
                        model: "claude-sonnet-4-6",
                        tools: [
                            MobileToolStep(
                                id: "un-t1",
                                label: "cargo test --workspace",
                                detail: "248 passed",
                                running: false,
                                failed: false
                            )
                        ]
                    ),
                    markdown: openUiSample,
                    timestampLabel: "09:31"
                )
            ],
            [
                MobileTodoItem(text: "Run workspace test suite", status: .completed),
                MobileTodoItem(text: "Verify UniFFI Swift bindings", status: .completed)
            ]
        )

        let sampleDiff = MobileWorktreeDiff(
            branch: "feat/diff-pane",
            files: [
                MobileDiffFile(
                    path: "src/diff.rs",
                    additions: 6,
                    deletions: 2,
                    lines: [
                        MobileDiffLine(kind: .hunkHeader, oldLine: nil, newLine: nil, text: "@@ -38,7 +38,11 @@ pub fn parse_unified_diff"),
                        MobileDiffLine(kind: .context, oldLine: 38, newLine: 38, text: "pub fn parse_unified_diff(raw: &str, branch: Option<String>) -> WorktreeDiff {"),
                        MobileDiffLine(kind: .context, oldLine: 39, newLine: 39, text: "    let mut files = Vec::new();"),
                        MobileDiffLine(kind: .removed, oldLine: 40, newLine: nil, text: "    let mut line_count = 0usize;"),
                        MobileDiffLine(kind: .removed, oldLine: 41, newLine: nil, text: "    let _ = branch;"),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 40, text: "    let mut current: Option<DiffFile> = None;"),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 41, text: "    let mut old_ln: u32 = 0;"),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 42, text: "    let mut new_ln: u32 = 0;"),
                        MobileDiffLine(kind: .context, oldLine: 42, newLine: 43, text: ""),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 44, text: "    let total_additions = files.iter().map(|f| f.additions).sum();"),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 45, text: "    let total_deletions = files.iter().map(|f| f.deletions).sum();"),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 46, text: "    WorktreeDiff { branch, files, total_additions, total_deletions }"),
                        MobileDiffLine(kind: .context, oldLine: 43, newLine: 47, text: "}")
                    ]
                ),
                MobileDiffFile(
                    path: "src/status.rs",
                    additions: 3,
                    deletions: 0,
                    lines: [
                        MobileDiffLine(kind: .hunkHeader, oldLine: nil, newLine: nil, text: "@@ -44,4 +44,7 @@ impl RowStatus"),
                        MobileDiffLine(kind: .context, oldLine: 44, newLine: 44, text: "    pub fn animates(self) -> bool {"),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 45, text: "        // Only Working animates inside the 14pt slot."),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 46, text: "        // NeedsYou and Unread remain steady dots."),
                        MobileDiffLine(kind: .context, oldLine: 45, newLine: 47, text: "        matches!(self, Self::Working)"),
                        MobileDiffLine(kind: .added, oldLine: nil, newLine: 48, text: "    }")
                    ]
                )
            ],
            totalAdditions: 9,
            totalDeletions: 2
        )

        var diffs: [String: MobileWorktreeDiff] = [:]
        diffs[sWorking.sessionKey] = sampleDiff
        diffs[sNeedsYou.sessionKey] = sampleDiff
        diffs[sUnread.sessionKey] = sampleDiff

        var pendingQuestions: [String: MobilePendingQuestion] = [:]
        pendingQuestions[sNeedsYou.sessionKey] = MobilePendingQuestion(
            id: "q-101",
            text: "Drop legacy index idx_sessions_old on staging?",
            detail: "DROP INDEX CONCURRENTLY IF EXISTS idx_sessions_old;",
            options: [
                MobileQuestionOption(
                    id: "allow_once",
                    label: "Allow once",
                    description: "Drop the legacy index and continue integration tests"
                ),
                MobileQuestionOption(
                    id: "keep_legacy",
                    label: "Keep for one release",
                    description: "Leave idx_sessions_old intact during staging verification"
                ),
                MobileQuestionOption(
                    id: "reject_once",
                    label: "Decline",
                    description: "Stop before modifying staging schema"
                )
            ],
            allowFreeText: true
        )

        let models: [MobileModelChoice] = [
            MobileModelChoice(agent: "claude", modelId: "claude-sonnet-4-6", label: "Claude Sonnet 4.6"),
            MobileModelChoice(agent: "claude", modelId: "claude-opus-4-6", label: "Claude Opus 4.6"),
            MobileModelChoice(agent: "codex", modelId: "gpt-5.4", label: "GPT-5.4"),
            MobileModelChoice(agent: "flsh", modelId: "claude-sonnet-4-6", label: "flsh · Sonnet 4.6")
        ]

        return State(
            banner: .ready(machineName: "macbook", onlineMachines: 2),
            machines: machines,
            projects: projects,
            sessions: [sNeedsYou, sWorking, sWorkingMobile, sUnread, sIdle],
            openSessionKey: sWorking.sessionKey,
            transcripts: transcripts,
            pendingQuestions: pendingQuestions,
            diffs: diffs,
            models: models
        )
    }
}
