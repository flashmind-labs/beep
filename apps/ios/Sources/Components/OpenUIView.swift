import SwiftUI

// MARK: - Declarative OpenUI AST

public enum OpenUITone: String, Sendable, Equatable, Hashable {
    case neutral
    case muted
    case mono
    case info
    case ok
    case warn
    case err
    case accent

    public var foregroundColor: Color {
        switch self {
        case .neutral, .accent: BeepTheme.fg
        case .muted, .info: BeepTheme.muted
        case .mono: BeepTheme.fg
        case .ok: BeepTheme.ok
        case .warn: BeepTheme.needsYou
        case .err: BeepTheme.err
        }
    }
}

public enum OpenUIButtonVariant: String, Sendable, Equatable, Hashable {
    case primary
    case secondary
    case quiet
    case danger
}

public struct OpenUIStatItem: Identifiable, Sendable, Equatable, Hashable {
    public var id: String
    public var label: String
    public var value: String
    public var detail: String?
    public var tone: OpenUITone

    public init(
        id: String = UUID().uuidString,
        label: String,
        value: String,
        detail: String? = nil,
        tone: OpenUITone = .neutral
    ) {
        self.id = id
        self.label = label
        self.value = value
        self.detail = detail
        self.tone = tone
    }
}

public struct OpenUIStatusItem: Identifiable, Sendable, Equatable, Hashable {
    public var id: String
    public var title: String
    public var subtitle: String?
    public var badge: String?
    public var tone: OpenUITone

    public init(
        id: String = UUID().uuidString,
        title: String,
        subtitle: String? = nil,
        badge: String? = nil,
        tone: OpenUITone = .neutral
    ) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.badge = badge
        self.tone = tone
    }
}

public struct OpenUIActionButton: Identifiable, Sendable, Equatable, Hashable {
    public var id: String
    public var label: String
    public var prompt: String
    public var variant: OpenUIButtonVariant

    public init(
        id: String = UUID().uuidString,
        label: String,
        prompt: String,
        variant: OpenUIButtonVariant = .secondary
    ) {
        self.id = id
        self.label = label
        self.prompt = prompt
        self.variant = variant
    }
}

/// Declarative OpenUI nodes rendered natively inside Beep chat transcripts.
public indirect enum OpenUINode: Identifiable, Sendable, Equatable, Hashable {
    case stack(id: String, direction: Axis, children: [OpenUINode])
    case card(id: String, title: String?, subtitle: String?, children: [OpenUINode])
    case heading(id: String, title: String, subtitle: String?)
    case text(id: String, content: String, tone: OpenUITone)
    case divider(id: String)
    case statGrid(id: String, columns: Int, stats: [OpenUIStatItem])
    case statusList(id: String, items: [OpenUIStatusItem])
    case table(id: String, columns: [String], rows: [[String]])
    case callout(id: String, tone: OpenUITone, title: String?, message: String)
    case actionRow(id: String, buttons: [OpenUIActionButton])

    public var id: String {
        switch self {
        case let .stack(id, _, _),
             let .card(id, _, _, _),
             let .heading(id, _, _),
             let .text(id, _, _),
             let .divider(id),
             let .statGrid(id, _, _),
             let .statusList(id, _),
             let .table(id, _, _),
             let .callout(id, _, _, _),
             let .actionRow(id, _):
            id
        }
    }
}

// MARK: - Native SwiftUI OpenUI Renderer

/// Renders declarative OpenUI blocks (`Card`, `StatGrid`, `StatusList`, `Table`, `Callout`, `ActionRow`)
/// in Beep's Calm + Diri surface ladder.
public struct OpenUIView: View {
    private let root: OpenUINode
    private let onAction: (String) -> Void

    public init(node: OpenUINode, onAction: @escaping (String) -> Void = { _ in }) {
        self.root = node
        self.onAction = onAction
    }

    public init?(source: String, onAction: @escaping (String) -> Void = { _ in }) {
        #if canImport(beep_mobile_ffiFFI)
        if let json = parseOpenuiJson(raw: source),
           let decoded = OpenUIJsonDecoder.decode(json: json)
        {
            self.root = decoded
            self.onAction = onAction
            return
        }
        #endif
        guard let parsed = OpenUILangParser.parse(source: source) else {
            return nil
        }
        self.root = parsed
        self.onAction = onAction
    }

    public var body: some View {
        OpenUINodeView(node: root, onAction: onAction)
    }
}

private struct OpenUINodeView: View {
    let node: OpenUINode
    let onAction: (String) -> Void

    var body: some View {
        switch node {
        case let .stack(_, direction, children):
            if direction == .horizontal {
                HStack(alignment: .top, spacing: 10) {
                    ForEach(children) { child in
                        OpenUINodeView(node: child, onAction: onAction)
                    }
                }
            } else {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(children) { child in
                        OpenUINodeView(node: child, onAction: onAction)
                    }
                }
            }

        case let .card(_, title, subtitle, children):
            VStack(alignment: .leading, spacing: 10) {
                if let title {
                    HeadingRow(title: title, subtitle: subtitle)
                }
                ForEach(children) { child in
                    OpenUINodeView(node: child, onAction: onAction)
                }
            }
            .padding(12)
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)

        case let .heading(_, title, subtitle):
            HeadingRow(title: title, subtitle: subtitle)

        case let .text(_, content, tone):
            Text(content)
                .font(tone == .mono ? BeepTheme.Typography.monoCode : BeepTheme.Typography.secondary)
                .foregroundStyle(tone.foregroundColor)

        case .divider:
            Rectangle()
                .fill(BeepTheme.hairline)
                .frame(height: 1)

        case let .statGrid(_, columns, stats):
            let clamped = max(1, min(columns, 2))
            let gridItems = Array(
                repeating: GridItem(.flexible(), spacing: 8, alignment: .top),
                count: clamped
            )
            LazyVGrid(columns: gridItems, alignment: .leading, spacing: 8) {
                ForEach(stats) { stat in
                    StatCardCell(stat: stat)
                }
            }

        case let .statusList(_, items):
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                    StatusListRow(item: item)
                    if index < items.count - 1 {
                        Rectangle()
                            .fill(BeepTheme.hairline)
                            .frame(height: 1)
                    }
                }
            }
            .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusLg)

        case let .table(_, columns, rows):
            TableBlockView(columns: columns, rows: rows)

        case let .callout(_, tone, title, message):
            CalloutBannerView(tone: tone, title: title, message: message)

        case let .actionRow(_, buttons):
            ActionButtonsRow(buttons: buttons, onAction: onAction)
        }
    }
}

private struct HeadingRow: View {
    let title: String
    let subtitle: String?

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(title)
                .font(BeepTheme.Typography.headline)
                .foregroundStyle(BeepTheme.fg)

            Spacer(minLength: 4)

            if let subtitle {
                Text(subtitle)
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.muted)
            }
        }
    }
}

private struct StatCardCell: View {
    let stat: OpenUIStatItem

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(stat.label)
                .font(BeepTheme.Typography.caption)
                .foregroundStyle(BeepTheme.muted)

            Text(stat.value)
                .font(.system(size: 18, weight: .semibold, design: .default))
                .foregroundStyle(BeepTheme.fg)

            if let detail = stat.detail {
                Text(detail)
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(stat.tone.foregroundColor)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(11)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
    }
}

private struct StatusListRow: View {
    let item: OpenUIStatusItem

    private var indicatorState: BeepIndicatorState {
        switch item.tone {
        case .ok: .unread
        case .warn: .needsYou
        case .err: .failed
        default: .idle
        }
    }

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            StatusIndicator(state: indicatorState)

            VStack(alignment: .leading, spacing: 2) {
                Text(item.title)
                    .font(BeepTheme.Typography.body)
                    .foregroundStyle(BeepTheme.fg)
                    .lineLimit(1)

                if let subtitle = item.subtitle {
                    Text(subtitle)
                        .font(BeepTheme.Typography.monoPath)
                        .foregroundStyle(BeepTheme.muted)
                        .lineLimit(1)
                }
            }

            Spacer(minLength: 8)

            if let badge = item.badge {
                Text(badge)
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(item.tone.foregroundColor)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }
}

private struct TableBlockView: View {
    let columns: [String]
    let rows: [[String]]

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            VStack(alignment: .leading, spacing: 0) {
                if !columns.isEmpty {
                    HStack(spacing: 0) {
                        ForEach(Array(columns.enumerated()), id: \.offset) { _, col in
                            Text(col)
                                .font(BeepTheme.Typography.caption)
                                .foregroundStyle(BeepTheme.muted)
                                .frame(minWidth: 96, maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 8)
                        }
                    }
                    .background(BeepTheme.elevated)

                    Rectangle()
                        .fill(BeepTheme.hairline)
                        .frame(height: 1)
                }

                ForEach(Array(rows.enumerated()), id: \.offset) { rowIndex, row in
                    HStack(spacing: 0) {
                        ForEach(Array(row.enumerated()), id: \.offset) { _, cell in
                            Text(cell)
                                .font(BeepTheme.Typography.monoPath)
                                .foregroundStyle(BeepTheme.fg)
                                .frame(minWidth: 96, maxWidth: .infinity, alignment: .leading)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 8)
                        }
                    }
                    if rowIndex < rows.count - 1 {
                        Rectangle()
                            .fill(BeepTheme.hairline)
                            .frame(height: 1)
                    }
                }
            }
        }
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
    }
}

private struct CalloutBannerView: View {
    let tone: OpenUITone
    let title: String?
    let message: String

    var body: some View {
        HStack(alignment: .top, spacing: 10) {
            RoundedRectangle(cornerRadius: 1.5, style: .continuous)
                .fill(tone.foregroundColor)
                .frame(width: 3)

            VStack(alignment: .leading, spacing: 3) {
                if let title {
                    Text(title)
                        .font(BeepTheme.Typography.control)
                        .foregroundStyle(BeepTheme.fg)
                }
                Text(message)
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.muted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.vertical, 2)

            Spacer(minLength: 0)
        }
        .padding(10)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
    }
}

private struct ActionButtonsRow: View {
    let buttons: [OpenUIActionButton]
    let onAction: (String) -> Void

    var body: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(buttons) { btn in
                    Button {
                        onAction(btn.prompt)
                    } label: {
                        Text(btn.label)
                            .font(BeepTheme.Typography.control)
                            .foregroundStyle(foreground(for: btn.variant))
                            .padding(.horizontal, 12)
                            .frame(height: BeepTheme.controlHeight)
                            .background(
                                background(for: btn.variant),
                                in: RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                            )
                            .overlay(
                                RoundedRectangle(cornerRadius: BeepTheme.radiusMd, style: .continuous)
                                    .strokeBorder(border(for: btn.variant), lineWidth: 1)
                            )
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }

    private func foreground(for variant: OpenUIButtonVariant) -> Color {
        switch variant {
        case .primary: BeepTheme.frame
        case .secondary: BeepTheme.fg
        case .quiet: BeepTheme.muted
        case .danger: BeepTheme.err
        }
    }

    private func background(for variant: OpenUIButtonVariant) -> Color {
        switch variant {
        case .primary: BeepTheme.fg
        case .secondary: BeepTheme.elevated
        case .quiet: Color.clear
        case .danger: BeepTheme.diffDelBg
        }
    }

    private func border(for variant: OpenUIButtonVariant) -> Color {
        switch variant {
        case .primary: BeepTheme.fg
        case .secondary: BeepTheme.hairlineStrong
        case .quiet: BeepTheme.hairline
        case .danger: BeepTheme.err.opacity(0.45)
        }
    }
}

// MARK: - OpenUI Lang Line-by-Line Parser

public enum OpenUILangParser {
    private enum Expr {
        case string(String)
        case number(Double)
        case bool(Bool)
        case null
        case ident(String)
        case array([Expr])
        case action(String)
        case call(name: String, args: [Expr])
    }

    public static func parse(source: String) -> OpenUINode? {
        var bindings: [String: Expr] = [:]
        var orderedNames: [String] = []

        for rawLine in source.split(whereSeparator: \.isNewline) {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.isEmpty || line.hasPrefix("//") || line.hasPrefix("#") {
                continue
            }
            guard let eqIndex = firstTopLevelEquals(in: line) else {
                continue
            }
            let lhs = line[..<eqIndex].trimmingCharacters(in: .whitespaces)
            let rhs = line[line.index(after: eqIndex)...].trimmingCharacters(in: .whitespaces)
            guard !lhs.isEmpty else { continue }

            var scanner = ScannerState(rhs)
            if let expr = scanner.parseExpr() {
                bindings[lhs] = expr
                orderedNames.append(lhs)
            }
        }

        let entryName = bindings["root"] != nil ? "root" : orderedNames.first
        guard let rootKey = entryName, let rootExpr = bindings[rootKey] else {
            return nil
        }

        var visited: Set<String> = [rootKey]
        return buildNode(id: rootKey, expr: rootExpr, bindings: bindings, visited: &visited)
    }

    private static func firstTopLevelEquals(in line: String) -> String.Index? {
        var inQuotes = false
        var escaped = false
        var depth = 0

        for idx in line.indices {
            let ch = line[idx]
            if escaped {
                escaped = false
                continue
            }
            if ch == "\\" && inQuotes {
                escaped = true
                continue
            }
            if ch == "\"" {
                inQuotes.toggle()
                continue
            }
            if !inQuotes {
                if ch == "(" || ch == "[" {
                    depth += 1
                } else if ch == ")" || ch == "]" {
                    depth = max(0, depth - 1)
                } else if ch == "=" && depth == 0 {
                    return idx
                }
            }
        }
        return nil
    }

    private static func resolve(
        _ expr: Expr,
        bindings: [String: Expr],
        visited: inout Set<String>
    ) -> (String, Expr) {
        if case let .ident(name) = expr, !visited.contains(name), let target = bindings[name] {
            visited.insert(name)
            return (name, target)
        }
        return (UUID().uuidString, expr)
    }

    private static func buildNode(
        id: String,
        expr: Expr,
        bindings: [String: Expr],
        visited: inout Set<String>
    ) -> OpenUINode? {
        let resolved: Expr
        if case let .ident(ref) = expr, !visited.contains(ref), let next = bindings[ref] {
            visited.insert(ref)
            resolved = next
        } else {
            resolved = expr
        }

        guard case let .call(name, args) = resolved else {
            if let str = stringValue(resolved) {
                return .text(id: id, content: str, tone: .neutral)
            }
            return nil
        }

        switch name {
        case "Stack":
            let children = resolveChildNodes(args.first, bindings: bindings, visited: &visited)
            let dirString = args.count > 1 ? stringValue(args[1]) : nil
            let axis: Axis = (dirString == "row") ? .horizontal : .vertical
            return .stack(id: id, direction: axis, children: children)

        case "Card":
            let children = resolveChildNodes(args.first, bindings: bindings, visited: &visited)
            let title = args.count > 1 ? stringValue(args[1]) : nil
            let subtitle = args.count > 2 ? stringValue(args[2]) : nil
            return .card(id: id, title: title, subtitle: subtitle, children: children)

        case "Heading", "CardHeader":
            let title = args.first.flatMap(stringValue) ?? ""
            let subtitle = args.count > 1 ? stringValue(args[1]) : nil
            return .heading(id: id, title: title, subtitle: subtitle)

        case "Text":
            let text = args.first.flatMap(stringValue) ?? ""
            let tone = args.count > 1 ? toneValue(args[1]) : .neutral
            return .text(id: id, content: text, tone: tone)

        case "Divider":
            return .divider(id: id)

        case "Grid":
            let rawItems = arrayElements(args.first)
            let columns = args.count > 1 ? intValue(args[1]) ?? 2 : 2
            var stats: [OpenUIStatItem] = []
            var fallbackChildren: [OpenUINode] = []

            for element in rawItems {
                var branchVisited = visited
                let (itemId, itemExpr) = resolve(element, bindings: bindings, visited: &branchVisited)
                if let stat = parseStat(id: itemId, expr: itemExpr) {
                    stats.append(stat)
                } else if let node = buildNode(id: itemId, expr: itemExpr, bindings: bindings, visited: &branchVisited) {
                    fallbackChildren.append(node)
                }
            }

            if !stats.isEmpty {
                return .statGrid(id: id, columns: columns, stats: stats)
            }
            return .stack(id: id, direction: .vertical, children: fallbackChildren)

        case "Stat", "StatCard":
            if let stat = parseStat(id: id, expr: resolved) {
                return .statGrid(id: id, columns: 1, stats: [stat])
            }
            return nil

        case "List":
            let rawItems = arrayElements(args.first)
            var statusItems: [OpenUIStatusItem] = []
            for element in rawItems {
                var branchVisited = visited
                let (itemId, itemExpr) = resolve(element, bindings: bindings, visited: &branchVisited)
                if let row = parseStatusItem(id: itemId, expr: itemExpr) {
                    statusItems.append(row)
                }
            }
            return .statusList(id: id, items: statusItems)

        case "Row", "KV":
            if let row = parseStatusItem(id: id, expr: resolved) {
                return .statusList(id: id, items: [row])
            }
            return nil

        case "Table":
            let cols = arrayElements(args.first).compactMap(stringValue)
            let rawRows = args.count > 1 ? arrayElements(args[1]) : []
            let rows: [[String]] = rawRows.map { rowExpr in
                arrayElements(rowExpr).map { stringValue($0) ?? "" }
            }
            return .table(id: id, columns: cols, rows: rows)

        case "Callout":
            let tone = args.first.map(toneValue) ?? .info
            let text = args.count > 1 ? (stringValue(args[1]) ?? "") : ""
            let title = args.count > 2 ? stringValue(args[2]) : nil
            return .callout(id: id, tone: tone, title: title, message: text)

        case "Actions", "Buttons":
            let rawItems = arrayElements(args.first)
            var buttons: [OpenUIActionButton] = []
            for element in rawItems {
                var branchVisited = visited
                let (btnId, btnExpr) = resolve(element, bindings: bindings, visited: &branchVisited)
                if let button = parseButton(id: btnId, expr: btnExpr) {
                    buttons.append(button)
                }
            }
            return .actionRow(id: id, buttons: buttons)

        default:
            return nil
        }
    }

    private static func resolveChildNodes(
        _ expr: Expr?,
        bindings: [String: Expr],
        visited: inout Set<String>
    ) -> [OpenUINode] {
        guard let expr else { return [] }
        return arrayElements(expr).compactMap { child in
            var branchVisited = visited
            let (childId, childExpr) = resolve(child, bindings: bindings, visited: &branchVisited)
            return buildNode(id: childId, expr: childExpr, bindings: bindings, visited: &branchVisited)
        }
    }

    private static func parseStat(id: String, expr: Expr) -> OpenUIStatItem? {
        guard case let .call(name, args) = expr, name == "Stat" || name == "StatCard" else {
            return nil
        }
        let label = args.first.flatMap(stringValue) ?? ""
        let value = args.count > 1 ? (stringValue(args[1]) ?? "") : ""
        let detail = args.count > 2 ? stringValue(args[2]) : nil
        let tone = args.count > 3 ? toneValue(args[3]) : .neutral
        return OpenUIStatItem(id: id, label: label, value: value, detail: detail, tone: tone)
    }

    private static func parseStatusItem(id: String, expr: Expr) -> OpenUIStatusItem? {
        guard case let .call(name, args) = expr else { return nil }
        if name == "Row" {
            let title = args.first.flatMap(stringValue) ?? ""
            let subtitle = args.count > 1 ? stringValue(args[1]) : nil
            let badge = args.count > 2 ? stringValue(args[2]) : nil
            let tone = args.count > 3 ? toneValue(args[3]) : .neutral
            return OpenUIStatusItem(id: id, title: title, subtitle: subtitle, badge: badge, tone: tone)
        }
        if name == "KV" {
            let label = args.first.flatMap(stringValue) ?? ""
            let val = args.count > 1 ? stringValue(args[1]) : nil
            let tone = args.count > 2 ? toneValue(args[2]) : .neutral
            return OpenUIStatusItem(id: id, title: label, subtitle: nil, badge: val, tone: tone)
        }
        return nil
    }

    private static func parseButton(id: String, expr: Expr) -> OpenUIActionButton? {
        guard case let .call(name, args) = expr, name == "Button" else { return nil }
        let label = args.first.flatMap(stringValue) ?? "Run"
        let prompt: String = if args.count > 1 {
            switch args[1] {
            case let .action(p): p
            default: stringValue(args[1]) ?? label
            }
        } else {
            label
        }
        let variantRaw = args.count > 2 ? (stringValue(args[2]) ?? "secondary") : "secondary"
        let variant = OpenUIButtonVariant(rawValue: variantRaw) ?? .secondary
        return OpenUIActionButton(id: id, label: label, prompt: prompt, variant: variant)
    }

    private static func arrayElements(_ expr: Expr?) -> [Expr] {
        guard let expr else { return [] }
        if case let .array(items) = expr {
            return items
        }
        return [expr]
    }

    private static func stringValue(_ expr: Expr) -> String? {
        switch expr {
        case let .string(s):
            return s
        case let .number(n):
            if n.rounded() == n {
                return String(Int(n))
            }
            return String(n)
        case let .bool(b):
            return b ? "true" : "false"
        case .null:
            return nil
        case let .ident(i):
            return i
        case let .action(p):
            return p
        case .array, .call:
            return nil
        }
    }

    private static func intValue(_ expr: Expr) -> Int? {
        if case let .number(n) = expr {
            return Int(n)
        }
        if case let .string(s) = expr {
            return Int(s)
        }
        return nil
    }

    private static func toneValue(_ expr: Expr) -> OpenUITone {
        guard let raw = stringValue(expr) else { return .neutral }
        return OpenUITone(rawValue: raw) ?? .neutral
    }

    // MARK: - Recursive Descent Expression Scanner

    private struct ScannerState {
        private let chars: [Character]
        private var index: Int = 0

        init(_ input: String) {
            self.chars = Array(input)
        }

        mutating func parseExpr() -> Expr? {
            skipWhitespace()
            guard index < chars.count else { return nil }
            let ch = chars[index]

            if ch == "\"" {
                return parseString()
            }
            if ch == "[" {
                return parseArray()
            }
            if ch == "@" {
                return parseAction()
            }
            if ch.isNumber || ch == "-" {
                return parseNumber()
            }
            if ch.isLetter || ch == "_" {
                return parseIdentifierOrCall()
            }
            return nil
        }

        private mutating func skipWhitespace() {
            while index < chars.count, chars[index].isWhitespace {
                index += 1
            }
        }

        private mutating func parseString() -> Expr? {
            guard index < chars.count, chars[index] == "\"" else { return nil }
            index += 1
            var out = ""
            while index < chars.count {
                let c = chars[index]
                index += 1
                if c == "\\" && index < chars.count {
                    let next = chars[index]
                    index += 1
                    switch next {
                    case "n": out.append("\n")
                    case "t": out.append("\t")
                    case "\"": out.append("\"")
                    case "\\": out.append("\\")
                    default: out.append(next)
                    }
                } else if c == "\"" {
                    return .string(out)
                } else {
                    out.append(c)
                }
            }
            return .string(out)
        }

        private mutating func parseArray() -> Expr? {
            guard index < chars.count, chars[index] == "[" else { return nil }
            index += 1
            var items: [Expr] = []
            while index < chars.count {
                skipWhitespace()
                if index < chars.count, chars[index] == "]" {
                    index += 1
                    break
                }
                if let item = parseExpr() {
                    items.append(item)
                } else {
                    break
                }
                skipWhitespace()
                if index < chars.count, chars[index] == "," {
                    index += 1
                }
            }
            return .array(items)
        }

        private mutating func parseAction() -> Expr? {
            guard index < chars.count, chars[index] == "@" else { return nil }
            index += 1
            _ = readIdentifier()
            skipWhitespace()
            guard index < chars.count, chars[index] == "(" else {
                return .action("")
            }
            index += 1
            let inner = parseExpr()
            skipWhitespace()
            if index < chars.count, chars[index] == ")" {
                index += 1
            }
            if let inner, let text = OpenUILangParser.stringValue(inner) {
                return .action(text)
            }
            return .action("")
        }

        private mutating func parseNumber() -> Expr? {
            let start = index
            if index < chars.count, chars[index] == "-" {
                index += 1
            }
            while index < chars.count, chars[index].isNumber || chars[index] == "." {
                index += 1
            }
            let raw = String(chars[start..<index])
            if let value = Double(raw) {
                return .number(value)
            }
            return nil
        }

        private mutating func parseIdentifierOrCall() -> Expr? {
            let name = readIdentifier()
            guard !name.isEmpty else { return nil }
            if name == "true" { return .bool(true) }
            if name == "false" { return .bool(false) }
            if name == "null" { return .null }

            skipWhitespace()
            if index < chars.count, chars[index] == "(" {
                index += 1
                var args: [Expr] = []
                while index < chars.count {
                    skipWhitespace()
                    if index < chars.count, chars[index] == ")" {
                        index += 1
                        break
                    }
                    if let arg = parseExpr() {
                        args.append(arg)
                    } else {
                        break
                    }
                    skipWhitespace()
                    if index < chars.count, chars[index] == "," {
                        index += 1
                    }
                }
                return .call(name: name, args: args)
            }
            return .ident(name)
        }

        private mutating func readIdentifier() -> String {
            let start = index
            while index < chars.count, chars[index].isLetter || chars[index].isNumber || chars[index] == "_" {
                index += 1
            }
            return String(chars[start..<index])
        }
    }
}

// MARK: - Normalized OpenUI JSON Decoder (from crates/mobile-ffi parse_openui_json)

public enum OpenUIJsonDecoder {
    public static func decode(json: String) -> OpenUINode? {
        guard let data = json.data(using: .utf8),
              let raw = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        else {
            return nil
        }
        var seq = 0
        return parseObject(raw, nextId: &seq)
    }

    private static func parseObject(_ dict: [String: Any], nextId: inout Int) -> OpenUINode? {
        nextId += 1
        let nodeId = "json-\(nextId)"
        guard let kind = dict["kind"] as? String else { return nil }

        switch kind {
        case "stack":
            let axis: Axis = ((dict["direction"] as? String) == "row") ? .horizontal : .vertical
            let rawChildren = (dict["children"] as? [[String: Any]]) ?? []
            let children = rawChildren.compactMap { parseObject($0, nextId: &nextId) }
            return .stack(id: nodeId, direction: axis, children: children)

        case "card":
            let rawChildren = (dict["children"] as? [[String: Any]]) ?? []
            let children = rawChildren.compactMap { parseObject($0, nextId: &nextId) }
            return .card(id: nodeId, title: nil, subtitle: nil, children: children)

        case "divider":
            return .divider(id: nodeId)

        case "heading":
            let title = (dict["title"] as? String) ?? ""
            let subtitle = dict["subtitle"] as? String
            return .heading(id: nodeId, title: title, subtitle: subtitle)

        case "text", "badge":
            let text = (dict["text"] as? String) ?? ""
            let tone = parseTone(dict["tone"] as? String)
            return .text(id: nodeId, content: text, tone: tone)

        case "callout":
            let tone = parseTone(dict["tone"] as? String)
            let text = (dict["text"] as? String) ?? ""
            let title = dict["title"] as? String
            return .callout(id: nodeId, tone: tone, title: title, message: text)

        case "grid":
            let columns = (dict["columns"] as? Int) ?? 2
            let rawChildren = (dict["children"] as? [[String: Any]]) ?? []
            let stats = rawChildren.compactMap { item -> OpenUIStatItem? in
                guard (item["kind"] as? String) == "stat" else { return nil }
                nextId += 1
                return OpenUIStatItem(
                    id: "stat-\(nextId)",
                    label: (item["label"] as? String) ?? "",
                    value: (item["value"] as? String) ?? "",
                    detail: item["detail"] as? String,
                    tone: parseTone(item["tone"] as? String)
                )
            }
            if !stats.isEmpty {
                return .statGrid(id: nodeId, columns: columns, stats: stats)
            }
            let fallback = rawChildren.compactMap { parseObject($0, nextId: &nextId) }
            return .stack(id: nodeId, direction: .vertical, children: fallback)

        case "stat":
            let stat = OpenUIStatItem(
                id: nodeId,
                label: (dict["label"] as? String) ?? "",
                value: (dict["value"] as? String) ?? "",
                detail: dict["detail"] as? String,
                tone: parseTone(dict["tone"] as? String)
            )
            return .statGrid(id: nodeId, columns: 1, stats: [stat])

        case "list":
            let rawItems = (dict["items"] as? [[String: Any]]) ?? []
            let items = rawItems.compactMap { item -> OpenUIStatusItem? in
                nextId += 1
                return parseStatusItem(item, id: "row-\(nextId)")
            }
            return .statusList(id: nodeId, items: items)

        case "row", "kv":
            if let single = parseStatusItem(dict, id: nodeId) {
                return .statusList(id: nodeId, items: [single])
            }
            return nil

        case "table":
            let columns = (dict["columns"] as? [String]) ?? []
            let rows = (dict["rows"] as? [[String]]) ?? []
            return .table(id: nodeId, columns: columns, rows: rows)

        case "actions":
            let rawButtons = (dict["buttons"] as? [[String: Any]]) ?? []
            let buttons = rawButtons.compactMap { btn -> OpenUIActionButton? in
                guard let label = btn["label"] as? String else { return nil }
                nextId += 1
                let prompt = (btn["prompt"] as? String) ?? label
                let variant = OpenUIButtonVariant(rawValue: (btn["variant"] as? String) ?? "secondary") ?? .secondary
                return OpenUIActionButton(id: "btn-\(nextId)", label: label, prompt: prompt, variant: variant)
            }
            return .actionRow(id: nodeId, buttons: buttons)

        default:
            return nil
        }
    }

    private static func parseStatusItem(_ dict: [String: Any], id: String) -> OpenUIStatusItem? {
        let kind = dict["kind"] as? String
        if kind == "row" {
            return OpenUIStatusItem(
                id: id,
                title: (dict["title"] as? String) ?? "",
                subtitle: dict["subtitle"] as? String,
                badge: dict["badge"] as? String,
                tone: parseTone(dict["tone"] as? String)
            )
        }
        if kind == "kv" {
            return OpenUIStatusItem(
                id: id,
                title: (dict["label"] as? String) ?? "",
                subtitle: nil,
                badge: dict["value"] as? String,
                tone: parseTone(dict["tone"] as? String)
            )
        }
        return nil
    }

    private static func parseTone(_ raw: String?) -> OpenUITone {
        guard let raw else { return .neutral }
        return OpenUITone(rawValue: raw) ?? .neutral
    }
}
