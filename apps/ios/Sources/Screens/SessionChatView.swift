import SwiftUI
import UIKit

/// Native SwiftUI session conversation screen with `AttributedString(markdown:)` prose,
/// copyable SF Mono code blocks, native OpenUI blocks, quiet single-line tool rows,
/// a collapsible todo bar above a floating `#1F1F1F` composer, and toolbar buttons for
/// Changes (`DiffSheet`) and Preview (`HtmlPreviewSheet`).
public struct SessionChatView: View {
    @Bindable private var store: BeepStore
    private let sessionRow: MobileSessionRow

    @State private var replyText = ""
    @State private var isTodoExpanded = false
    @State private var isShowingDiffSheet = false
    @State private var isShowingPreviewSheet = false
    @FocusState private var isComposerFocused: Bool

    public init(store: BeepStore, sessionRow: MobileSessionRow) {
        self.store = store
        self.sessionRow = sessionRow
    }

    private var activeDetail: MobileSessionDetail? {
        guard let detail = store.openSession,
              detail.row.sessionKey == sessionRow.sessionKey
        else {
            return nil
        }
        return detail
    }

    private var currentRow: MobileSessionRow {
        activeDetail?.row
            ?? store.sessions.first(where: { $0.sessionKey == sessionRow.sessionKey })
            ?? sessionRow
    }

    private var entries: [MobileChatEntry] {
        activeDetail?.entries ?? []
    }

    private var todos: [MobileTodoItem] {
        activeDetail?.todos ?? []
    }

    public var body: some View {
        ZStack {
            BeepTheme.frame.ignoresSafeArea()

            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 18) {
                        sessionMetaHeader

                        if case .loading = activeDetail?.load,
                           entries.isEmpty,
                           activeDetail?.pendingQuestion == nil
                        {
                            HStack(spacing: 10) {
                                StatusIndicator(state: .working)
                                Text("Loading transcript...")
                                    .font(BeepTheme.Typography.secondary)
                                    .foregroundStyle(BeepTheme.muted)
                            }
                            .padding(.vertical, 12)
                        }

                        ForEach(entries) { entry in
                            ChatEntryView(
                                entry: entry,
                                onOpenUIAction: { prompt in
                                    store.sendPrompt(
                                        machineId: currentRow.machineId,
                                        sessionId: currentRow.id,
                                        text: prompt
                                    )
                                }
                            )
                            .id(entry.id)
                        }

                        if let question = activeDetail?.pendingQuestion {
                            PendingQuestionCard(question: question) { answer in
                                store.answerQuestion(
                                    questionId: question.id,
                                    answer: answer
                                )
                            }
                            .id("pending-question-\(question.id)")
                        }
                    }
                    .padding(.horizontal, 16)
                    .padding(.top, 12)
                    .padding(.bottom, 24)
                }
                .scrollDismissesKeyboard(.interactively)
                .onChange(of: entries.count) { _, _ in
                    if let questionId = activeDetail?.pendingQuestion?.id {
                        withAnimation(.easeOut(duration: 0.18)) {
                            proxy.scrollTo("pending-question-\(questionId)", anchor: .bottom)
                        }
                    } else if let lastId = entries.last?.id {
                        withAnimation(.easeOut(duration: 0.18)) {
                            proxy.scrollTo(lastId, anchor: .bottom)
                        }
                    }
                }
                .onChange(of: activeDetail?.pendingQuestion?.id) { _, questionId in
                    if let questionId {
                        withAnimation(.easeOut(duration: 0.18)) {
                            proxy.scrollTo("pending-question-\(questionId)", anchor: .bottom)
                        }
                    }
                }
            }
        }
        .safeAreaInset(edge: .bottom) {
            bottomDock
        }
        .navigationTitle(currentRow.projectName ?? currentRow.machineName)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItemGroup(placement: .topBarTrailing) {
                Button {
                    BeepHaptics.lightTap()
                    isShowingDiffSheet = true
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: "plusminus")
                            .font(.system(size: 12, weight: .medium))
                        if currentRow.changedFiles > 0 {
                            Text("\(currentRow.changedFiles)")
                                .font(BeepTheme.Typography.monoCount)
                        }
                    }
                    .foregroundStyle(BeepTheme.fg)
                }
                .accessibilityLabel("Changes")

                Button {
                    BeepHaptics.lightTap()
                    isShowingPreviewSheet = true
                } label: {
                    Image(systemName: "safari")
                        .font(.system(size: 14, weight: .regular))
                        .foregroundStyle(BeepTheme.fg)
                }
                .accessibilityLabel("Preview")
            }
        }
        .sheet(isPresented: $isShowingDiffSheet) {
            DiffSheet(diff: store.openDiff, sessionTitle: currentRow.title)
        }
        .sheet(isPresented: $isShowingPreviewSheet) {
            HtmlPreviewSheet(
                title: "Preview",
                content: HtmlPreviewSheet.defaultArtifactPreview(
                    sessionTitle: currentRow.title,
                    branch: currentRow.branch
                )
            )
        }
        .onAppear {
            if activeDetail == nil {
                store.selectSession(sessionRow)
            }
        }
    }

    // MARK: - Subviews

    private var sessionMetaHeader: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                StatusIndicator(status: currentRow.status)

                Text(currentRow.title)
                    .font(BeepTheme.Typography.headline)
                    .foregroundStyle(BeepTheme.fg)
            }

            HStack(spacing: 6) {
                Text("\(currentRow.agent) · \(currentRow.machineName)")
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.muted)

                if let branch = currentRow.branch, !branch.isEmpty {
                    Text("·")
                        .foregroundStyle(BeepTheme.dim)
                    Text(branch)
                        .font(BeepTheme.Typography.monoCount)
                        .foregroundStyle(BeepTheme.muted)
                }

                if let cwd = currentRow.cwd, !cwd.isEmpty {
                    Text("·")
                        .foregroundStyle(BeepTheme.dim)
                    Text(cwd)
                        .font(BeepTheme.Typography.monoCount)
                        .foregroundStyle(BeepTheme.dim)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
        }
        .padding(.bottom, 4)
    }

    private var bottomDock: some View {
        VStack(spacing: 8) {
            if !todos.isEmpty {
                CollapsibleTodoBar(
                    todos: todos,
                    isExpanded: $isTodoExpanded
                )
            }

            floatingComposer
        }
        .padding(.horizontal, 14)
        .padding(.top, 6)
        .padding(.bottom, 8)
        .background(BeepTheme.frame.opacity(0.95))
    }

    private var canAcceptTextInput: Bool {
        if let question = activeDetail?.pendingQuestion, question.allowFreeText {
            return true
        }
        return activeDetail?.canReply ?? true
    }

    private var composerPlaceholder: String {
        if let question = activeDetail?.pendingQuestion, question.allowFreeText {
            return "Answer or reply to \(currentRow.agent)..."
        }
        return canAcceptTextInput ? "Reply to \(currentRow.agent)..." : "Session is read-only"
    }

    private var floatingComposer: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .bottom, spacing: 10) {
                TextField(
                    composerPlaceholder,
                    text: $replyText,
                    axis: .vertical
                )
                .font(BeepTheme.Typography.body)
                .foregroundStyle(BeepTheme.fg)
                .lineLimit(1...6)
                .disabled(!canAcceptTextInput)
                .focused($isComposerFocused)

                Button {
                    sendReply()
                } label: {
                    Image(systemName: "arrow.up")
                        .font(.system(size: 13, weight: .semibold))
                        .foregroundStyle(canSend ? BeepTheme.frame : BeepTheme.dim)
                        .frame(width: 28, height: 28)
                        .background(canSend ? BeepTheme.fg : BeepTheme.activePill, in: Circle())
                }
                .buttonStyle(.plain)
                .disabled(!canSend)
                .accessibilityLabel("Send message")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .calmCard(fill: BeepTheme.elevated, radius: BeepTheme.radiusLg, borderColor: BeepTheme.hairlineStrong)
    }

    private var canSend: Bool {
        canAcceptTextInput
            && !replyText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func sendReply() {
        let trimmed = replyText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        replyText = ""

        if let question = activeDetail?.pendingQuestion, question.allowFreeText {
            store.answerQuestion(
                questionId: question.id,
                answer: trimmed
            )
        } else {
            store.sendPrompt(
                machineId: currentRow.machineId,
                sessionId: currentRow.id,
                text: trimmed
            )
        }
    }
}

// MARK: - Calm Pending Question Approval Card

private struct PendingQuestionCard: View {
    let question: MobilePendingQuestion
    let onAnswer: (String) -> Void

    private var trimmedDetail: String? {
        guard let detail = question.detail?.trimmingCharacters(in: .whitespacesAndNewlines),
              !detail.isEmpty
        else {
            return nil
        }
        return detail
    }

    private var primaryIndex: Int {
        if let idx = question.options.firstIndex(where: { option in
            let normalized = option.id.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return normalized.hasPrefix("allow") || normalized.hasPrefix("approve")
        }) {
            return idx
        }
        return 0
    }

    private var usesInlineRow: Bool {
        guard !question.options.isEmpty, question.options.count <= 3 else {
            return false
        }
        let hasDescriptions = question.options.contains { option in
            guard let desc = option.description?.trimmingCharacters(in: .whitespacesAndNewlines) else {
                return false
            }
            return !desc.isEmpty
        }
        if hasDescriptions {
            return false
        }
        let totalChars = question.options.reduce(0) { $0 + $1.label.count }
        return totalChars <= 42
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 8) {
                StatusIndicator(state: .needsYou)

                Text("Needs you")
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.needsYou)

                Spacer(minLength: 0)
            }

            Text(question.text)
                .font(BeepTheme.Typography.headline)
                .foregroundStyle(BeepTheme.fg)
                .fixedSize(horizontal: false, vertical: true)

            if let command = trimmedDetail {
                ScrollView(.horizontal, showsIndicators: false) {
                    Text(command)
                        .font(BeepTheme.Typography.monoCode)
                        .foregroundStyle(BeepTheme.fg)
                        .textSelection(.enabled)
                        .padding(.horizontal, 11)
                        .padding(.vertical, 9)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
            }

            if !question.options.isEmpty {
                if usesInlineRow {
                    HStack(spacing: 8) {
                        ForEach(Array(question.options.enumerated()), id: \.element.id) { index, option in
                            inlineOptionButton(option: option, isPrimary: index == primaryIndex)
                        }
                    }
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(Array(question.options.enumerated()), id: \.element.id) { index, option in
                            stackedOptionButton(option: option, isPrimary: index == primaryIndex)
                        }
                    }
                }
            }
        }
        .padding(14)
        .calmCard(
            fill: BeepTheme.elevated,
            radius: BeepTheme.radiusLg,
            borderColor: BeepTheme.needsYou.opacity(0.65)
        )
    }

    private func inlineOptionButton(option: MobileQuestionOption, isPrimary: Bool) -> some View {
        Button {
            onAnswer(option.id)
        } label: {
            Text(option.label)
                .font(BeepTheme.Typography.control)
                .foregroundStyle(isPrimary ? BeepTheme.frame : BeepTheme.fg)
                .padding(.horizontal, 13)
                .frame(height: BeepTheme.controlHeight)
                .background(
                    isPrimary ? BeepTheme.fg : BeepTheme.sheet,
                    in: RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                        .strokeBorder(
                            isPrimary ? BeepTheme.fg : BeepTheme.hairlineStrong,
                            lineWidth: 1
                        )
                )
        }
        .buttonStyle(.plain)
    }

    private func stackedOptionButton(option: MobileQuestionOption, isPrimary: Bool) -> some View {
        Button {
            onAnswer(option.id)
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(option.label)
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(isPrimary ? BeepTheme.frame : BeepTheme.fg)

                if let desc = option.description?.trimmingCharacters(in: .whitespacesAndNewlines),
                   !desc.isEmpty
                {
                    Text(desc)
                        .font(BeepTheme.Typography.caption)
                        .foregroundStyle(isPrimary ? BeepTheme.frame.opacity(0.75) : BeepTheme.muted)
                        .multilineTextAlignment(.leading)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 12)
            .padding(.vertical, 9)
            .background(
                isPrimary ? BeepTheme.fg : BeepTheme.sheet,
                in: RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
            )
            .overlay(
                RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                    .strokeBorder(
                        isPrimary ? BeepTheme.fg : BeepTheme.hairlineStrong,
                        lineWidth: 1
                    )
            )
        }
        .buttonStyle(.plain)
    }
}

// MARK: - Collapsible Todo Bar

private struct CollapsibleTodoBar: View {
    let todos: [MobileTodoItem]
    @Binding var isExpanded: Bool

    private var completedCount: Int {
        todos.filter { $0.status == .completed }.count
    }

    private var activeSummary: String {
        if let current = todos.first(where: { $0.status == .inProgress }) {
            return current.text
        }
        if let next = todos.first(where: { $0.status == .pending }) {
            return next.text
        }
        return "All tasks completed"
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                BeepHaptics.selectionChanged()
                withAnimation(.easeOut(duration: 0.16)) {
                    isExpanded.toggle()
                }
            } label: {
                HStack(spacing: 8) {
                    Text("\(completedCount)/\(todos.count)")
                        .font(BeepTheme.Typography.monoCount)
                        .foregroundStyle(completedCount == todos.count ? BeepTheme.ok : BeepTheme.muted)

                    Text(activeSummary)
                        .font(BeepTheme.Typography.caption)
                        .foregroundStyle(BeepTheme.fg)
                        .lineLimit(1)

                    Spacer(minLength: 8)

                    Image(systemName: isExpanded ? "chevron.down" : "chevron.up")
                        .font(.system(size: 10, weight: .semibold))
                        .foregroundStyle(BeepTheme.muted)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if isExpanded {
                Rectangle()
                    .fill(BeepTheme.hairline)
                    .frame(height: 1)

                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(todos.enumerated()), id: \.offset) { _, item in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            todoIcon(for: item.status)
                                .frame(width: 14)

                            Text(item.text)
                                .font(BeepTheme.Typography.caption)
                                .foregroundStyle(item.status == .completed ? BeepTheme.muted : BeepTheme.fg)
                                .strikethrough(item.status == .completed, color: BeepTheme.dim)
                        }
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 9)
            }
        }
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
    }

    @ViewBuilder
    private func todoIcon(for status: MobileTodoStatus) -> some View {
        switch status {
        case .completed:
            Image(systemName: "checkmark")
                .font(.system(size: 10, weight: .bold))
                .foregroundStyle(BeepTheme.ok)
        case .inProgress:
            Circle()
                .fill(BeepTheme.ok)
                .frame(width: 6, height: 6)
        case .pending:
            Circle()
                .strokeBorder(BeepTheme.dim, lineWidth: 1.2)
                .frame(width: 6, height: 6)
        }
    }
}

// MARK: - Chat Entry Renderer

private struct ChatEntryView: View {
    let entry: MobileChatEntry
    let onOpenUIAction: (String) -> Void

    var body: some View {
        switch entry.kind {
        case .user:
            HStack {
                Spacer(minLength: 36)
                VStack(alignment: .trailing, spacing: 4) {
                    MarkdownBlocksView(
                        markdown: entry.markdown,
                        onOpenUIAction: onOpenUIAction
                    )
                    .padding(.horizontal, 13)
                    .padding(.vertical, 10)
                    .calmCard(fill: BeepTheme.elevated, radius: BeepTheme.radiusLg)

                    if let ts = entry.timestampLabel {
                        Text(ts)
                            .font(BeepTheme.Typography.caption)
                            .foregroundStyle(BeepTheme.dim)
                    }
                }
            }

        case let .assistant(agent, model, tools):
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 6) {
                    Text(agent)
                        .font(BeepTheme.Typography.caption)
                        .foregroundStyle(BeepTheme.muted)

                    if let model, !model.isEmpty {
                        Text("· \(model)")
                            .font(BeepTheme.Typography.monoCount)
                            .foregroundStyle(BeepTheme.dim)
                    }

                    Spacer(minLength: 0)

                    if let ts = entry.timestampLabel {
                        Text(ts)
                            .font(BeepTheme.Typography.caption)
                            .foregroundStyle(BeepTheme.dim)
                    }
                }

                if !tools.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(tools) { step in
                            QuietToolRow(step: step)
                        }
                    }
                }

                if !entry.markdown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    MarkdownBlocksView(
                        markdown: entry.markdown,
                        onOpenUIAction: onOpenUIAction
                    )
                }
            }

        case .systemNote:
            HStack(spacing: 8) {
                Circle()
                    .fill(BeepTheme.needsYou)
                    .frame(width: 5, height: 5)
                Text(entry.markdown)
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.muted)
            }
            .padding(.vertical, 2)

        case .error:
            HStack(alignment: .top, spacing: 10) {
                RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                    .fill(BeepTheme.err)
                    .frame(width: 3)

                Text(entry.markdown)
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.err)
            }
            .padding(10)
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
        }
    }
}

// MARK: - Quiet Single-Line Tool Row

private struct QuietToolRow: View {
    let step: MobileToolStep

    private var indicatorState: BeepIndicatorState {
        if step.failed { return .failed }
        if step.running { return .working }
        return .idle
    }

    var body: some View {
        HStack(spacing: 8) {
            if step.running || step.failed {
                StatusIndicator(state: indicatorState)
            } else {
                Image(systemName: "checkmark")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(BeepTheme.dim)
                    .frame(width: BeepTheme.statusSlotSize, height: BeepTheme.statusSlotSize)
            }

            Text(step.label)
                .font(BeepTheme.Typography.secondary)
                .foregroundStyle(step.failed ? BeepTheme.err : BeepTheme.muted)
                .lineLimit(1)

            if let detail = step.detail, !detail.isEmpty {
                Text(detail)
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.dim)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }

            Spacer(minLength: 0)
        }
        .padding(.vertical, 2)
    }
}

// MARK: - Markdown, Copyable Code Blocks & OpenUI Segment Splitter

private enum MarkdownBlock: Identifiable {
    case prose(id: Int, text: String)
    case code(id: Int, language: String?, code: String)
    case openui(id: Int, source: String)

    var id: Int {
        switch self {
        case let .prose(id, _), let .code(id, _, _), let .openui(id, _):
            id
        }
    }
}

private struct MarkdownBlocksView: View {
    let markdown: String
    let onOpenUIAction: (String) -> Void

    private var blocks: [MarkdownBlock] {
        Self.parseBlocks(from: markdown)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(blocks) { block in
                switch block {
                case let .prose(_, text):
                    ProseParagraphsView(text: text)

                case let .code(_, language, code):
                    CopyableCodeBlockView(language: language, code: code)

                case let .openui(_, source):
                    if let view = OpenUIView(source: source, onAction: onOpenUIAction) {
                        view
                    } else {
                        CopyableCodeBlockView(language: "openui", code: source)
                    }
                }
            }
        }
    }

    private static func parseBlocks(from raw: String) -> [MarkdownBlock] {
        var results: [MarkdownBlock] = []
        var nextId = 0
        var proseLines: [String] = []
        var fenceLines: [String] = []
        var activeFenceLang: String?
        var insideFence = false

        func flushProse() {
            let joined = proseLines.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
            proseLines.removeAll(keepingCapacity: true)
            if !joined.isEmpty {
                results.append(.prose(id: nextId, text: joined))
                nextId += 1
            }
        }

        for line in raw.split(omittingEmptySubsequences: false, whereSeparator: \.isNewline) {
            let str = String(line)
            let trimmed = str.trimmingCharacters(in: .whitespaces)

            if trimmed.hasPrefix("```") {
                if insideFence {
                    let body = fenceLines.joined(separator: "\n")
                    fenceLines.removeAll(keepingCapacity: true)
                    let lang = activeFenceLang?.lowercased()
                    if lang == "openui" {
                        results.append(.openui(id: nextId, source: body))
                    } else {
                        results.append(.code(id: nextId, language: activeFenceLang, code: body))
                    }
                    nextId += 1
                    insideFence = false
                    activeFenceLang = nil
                } else {
                    flushProse()
                    let tag = String(trimmed.dropFirst(3)).trimmingCharacters(in: .whitespaces)
                    activeFenceLang = tag.isEmpty ? nil : tag
                    insideFence = true
                }
            } else if insideFence {
                fenceLines.append(str)
            } else {
                proseLines.append(str)
            }
        }

        if insideFence {
            let body = fenceLines.joined(separator: "\n")
            results.append(.code(id: nextId, language: activeFenceLang, code: body))
        } else {
            flushProse()
        }

        return results
    }
}

private struct ProseParagraphsView: View {
    let text: String

    private var paragraphs: [String] {
        text
            .components(separatedBy: "\n\n")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(paragraphs.enumerated()), id: \.offset) { _, paragraph in
                Text(attributed(for: paragraph))
                    .font(BeepTheme.Typography.body)
                    .foregroundStyle(BeepTheme.fg)
                    .lineSpacing(3)
                    .textSelection(.enabled)
            }
        }
    }

    private func attributed(for paragraph: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace
        )
        if let parsed = try? AttributedString(markdown: paragraph, options: options) {
            return parsed
        }
        return AttributedString(paragraph)
    }
}

private struct CopyableCodeBlockView: View {
    let language: String?
    let code: String
    @State private var didCopy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(language ?? "code")
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.muted)

                Spacer(minLength: 8)

                Button {
                    UIPasteboard.general.string = code
                    BeepHaptics.crispTick()
                    didCopy = true
                } label: {
                    HStack(spacing: 4) {
                        Image(systemName: didCopy ? "checkmark" : "doc.on.doc")
                            .font(.system(size: 10, weight: .medium))
                        Text(didCopy ? "Copied" : "Copy")
                            .font(BeepTheme.Typography.caption)
                    }
                    .foregroundStyle(didCopy ? BeepTheme.ok : BeepTheme.muted)
                }
                .buttonStyle(.plain)
            }
            .padding(.horizontal, 11)
            .padding(.vertical, 7)
            .background(BeepTheme.elevated)

            Rectangle()
                .fill(BeepTheme.hairline)
                .frame(height: 1)

            ScrollView(.horizontal, showsIndicators: false) {
                Text(code)
                    .font(BeepTheme.Typography.monoCode)
                    .foregroundStyle(BeepTheme.fg)
                    .textSelection(.enabled)
                    .padding(11)
            }
        }
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
    }
}
