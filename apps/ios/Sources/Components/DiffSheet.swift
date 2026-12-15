import SwiftUI

/// Clean unified diff sheet displaying branch stats, per-file `+N -M` headers,
/// dual old/new monospace line numbers, and muted green/red backgrounds.
public struct DiffSheet: View {
    private let diff: MobileWorktreeDiff?
    private let sessionTitle: String
    @Environment(\.dismiss) private var dismiss
    @State private var collapsedPaths: Set<String> = []

    public init(diff: MobileWorktreeDiff?, sessionTitle: String) {
        self.diff = diff
        self.sessionTitle = sessionTitle
    }

    public var body: some View {
        NavigationStack {
            ZStack {
                BeepTheme.frame.ignoresSafeArea()

                if let diff, !diff.files.isEmpty {
                    ScrollView {
                        VStack(alignment: .leading, spacing: 14) {
                            summaryBar(diff)

                            ForEach(diff.files, id: \.path) { file in
                                DiffFileCard(
                                    file: file,
                                    isCollapsed: collapsedPaths.contains(file.path),
                                    onToggle: {
                                        BeepHaptics.selectionChanged()
                                        if collapsedPaths.contains(file.path) {
                                            collapsedPaths.remove(file.path)
                                        } else {
                                            collapsedPaths.insert(file.path)
                                        }
                                    }
                                )
                            }
                        }
                        .padding(16)
                    }
                } else {
                    emptyState
                }
            }
            .navigationTitle("Changes")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Done") {
                        dismiss()
                    }
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.fg)
                }
            }
        }
    }

    private func summaryBar(_ diff: MobileWorktreeDiff) -> some View {
        HStack(spacing: 10) {
            if let branch = diff.branch, !branch.isEmpty {
                Label {
                    Text(branch)
                        .font(BeepTheme.Typography.monoPath)
                        .foregroundStyle(BeepTheme.fg)
                } icon: {
                    Image(systemName: "arrow.triangle.branch")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(BeepTheme.muted)
                }
            } else {
                Text(sessionTitle)
                    .font(BeepTheme.Typography.secondary)
                    .foregroundStyle(BeepTheme.muted)
                    .lineLimit(1)
            }

            Spacer(minLength: 8)

            Text("\(diff.files.count) \(diff.files.count == 1 ? "file" : "files")")
                .font(BeepTheme.Typography.caption)
                .foregroundStyle(BeepTheme.muted)

            HStack(spacing: 6) {
                Text("+\(diff.totalAdditions)")
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.ok)

                Text("-\(diff.totalDeletions)")
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.err)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .calmCard(fill: BeepTheme.sheet, radius: BeepTheme.radiusMd)
    }

    private var emptyState: some View {
        VStack(spacing: 8) {
            Image(systemName: "checkmark.circle")
                .font(.system(size: 24, weight: .regular))
                .foregroundStyle(BeepTheme.muted)

            Text("Working tree is clean")
                .font(BeepTheme.Typography.headline)
                .foregroundStyle(BeepTheme.fg)

            Text("File edits from this session will appear here.")
                .font(BeepTheme.Typography.secondary)
                .foregroundStyle(BeepTheme.muted)
        }
        .padding(24)
    }
}

private struct DiffFileCard: View {
    let file: MobileDiffFile
    let isCollapsed: Bool
    let onToggle: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button(action: onToggle) {
                HStack(spacing: 8) {
                    Image(systemName: isCollapsed ? "chevron.right" : "chevron.down")
                        .font(.system(size: 11, weight: .medium))
                        .foregroundStyle(BeepTheme.muted)
                        .frame(width: 14)

                    Text(file.path)
                        .font(BeepTheme.Typography.monoPath)
                        .foregroundStyle(BeepTheme.fg)
                        .lineLimit(1)
                        .truncationMode(.middle)

                    Spacer(minLength: 8)

                    HStack(spacing: 5) {
                        Text("+\(file.additions)")
                            .font(BeepTheme.Typography.monoCount)
                            .foregroundStyle(BeepTheme.ok)

                        Text("-\(file.deletions)")
                            .font(BeepTheme.Typography.monoCount)
                            .foregroundStyle(BeepTheme.err)
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(BeepTheme.elevated)
            }
            .buttonStyle(.plain)

            if !isCollapsed {
                Rectangle()
                    .fill(BeepTheme.hairline)
                    .frame(height: 1)

                ScrollView(.horizontal, showsIndicators: false) {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(file.lines.enumerated()), id: \.offset) { _, line in
                            DiffLineRow(line: line)
                        }
                    }
                    .frame(minWidth: 340, alignment: .leading)
                }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: BeepTheme.radiusLg, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: BeepTheme.radiusLg, style: .continuous)
                .strokeBorder(BeepTheme.hairline, lineWidth: 1)
        )
    }
}

private struct DiffLineRow: View {
    let line: MobileDiffLine

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            if line.kind == .hunkHeader {
                Text(line.text)
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.muted)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(BeepTheme.elevated.opacity(0.65))
            } else {
                Text(line.oldLine.map(String.init) ?? "")
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.dim)
                    .frame(width: 34, alignment: .trailing)
                    .padding(.trailing, 6)

                Text(line.newLine.map(String.init) ?? "")
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.dim)
                    .frame(width: 34, alignment: .trailing)
                    .padding(.trailing, 8)

                Text(prefixMarker)
                    .font(BeepTheme.Typography.monoPath)
                    .foregroundStyle(prefixColor)
                    .frame(width: 14, alignment: .center)

                Text(line.text.isEmpty ? " " : line.text)
                    .font(BeepTheme.Typography.monoPath)
                    .foregroundStyle(textColor)
                    .padding(.trailing, 14)
                    .fixedSize(horizontal: true, vertical: false)

                Spacer(minLength: 0)
            }
        }
        .padding(.vertical, line.kind == .hunkHeader ? 0 : 2)
        .background(rowBackground)
    }

    private var prefixMarker: String {
        switch line.kind {
        case .added: "+"
        case .removed: "-"
        case .context, .hunkHeader: " "
        }
    }

    private var prefixColor: Color {
        switch line.kind {
        case .added: BeepTheme.ok
        case .removed: BeepTheme.err
        case .context, .hunkHeader: BeepTheme.dim
        }
    }

    private var textColor: Color {
        switch line.kind {
        case .added, .removed, .context: BeepTheme.fg
        case .hunkHeader: BeepTheme.muted
        }
    }

    private var rowBackground: Color {
        switch line.kind {
        case .added: BeepTheme.diffAddBg
        case .removed: BeepTheme.diffDelBg
        case .context: BeepTheme.sheet
        case .hunkHeader: Color.clear
        }
    }
}
