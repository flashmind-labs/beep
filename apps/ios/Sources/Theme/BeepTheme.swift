import SwiftUI
import UIKit

/// User-selectable appearance preference stored in app settings.
public enum BeepAppearanceMode: String, CaseIterable, Identifiable, Sendable {
    case system
    case dark
    case light

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .system: "System"
        case .dark: "Dark"
        case .light: "Light"
        }
    }

    public var colorScheme: ColorScheme? {
        switch self {
        case .system: nil
        case .dark: .dark
        case .light: .light
        }
    }
}

/// Pure achromatic Calm + Diri color and typography system for Beep iOS.
///
/// Dark surface ladder:  `#111111 -> #171717 -> #1F1F1F -> #262626`
/// Light surface ladder: `#F4F4F5 -> #FAFAFA -> #FFFFFF -> #E9E9EC`
/// Chrome uses SF Pro at reading sizes; SF Mono is reserved strictly for code,
/// file paths, unified diffs, and tabular counts.
public enum BeepTheme {
    // MARK: - Surface Ladder

    /// Outer app background (`#111111` dark, `#F4F4F5` light).
    public static let frame = adaptive(dark: 0x111111, light: 0xF4F4F5)

    /// Primary content sheet / card surface (`#171717` dark, `#FAFAFA` light).
    public static let sheet = adaptive(dark: 0x171717, light: 0xFAFAFA)

    /// Elevated control / floating composer surface (`#1F1F1F` dark, `#FFFFFF` light).
    public static let elevated = adaptive(dark: 0x1F1F1F, light: 0xFFFFFF)

    /// Active row or selected tab pill (`#262626` dark, `#E9E9EC` light).
    public static let activePill = adaptive(dark: 0x262626, light: 0xE9E9EC)

    /// 1pt hairline border (`#262626` dark, `#E4E4E7` light).
    public static let hairline = adaptive(dark: 0x262626, light: 0xE4E4E7)

    /// Emphasized border for focused inputs (`#363636` dark, `#D4D4D8` light).
    public static let hairlineStrong = adaptive(dark: 0x363636, light: 0xD4D4D8)

    // MARK: - Foreground Ladder

    /// Primary reading text and primary button fill (`#E7E7E7` dark, `#18181B` light).
    public static let fg = adaptive(dark: 0xE7E7E7, light: 0x18181B)

    /// Secondary descriptions and metadata (`#8E8E93` dark, `#636366` light).
    public static let muted = adaptive(dark: 0x8E8E93, light: 0x636366)

    /// Quiet timestamps, line numbers, and disabled text (`#636366` dark, `#8E8E93` light).
    public static let dim = adaptive(dark: 0x636366, light: 0x8E8E93)

    // MARK: - Semantic Status Accents

    /// Attention / approval required (`#F59E0B` dark, `#D97706` light).
    public static let needsYou = adaptive(dark: 0xF59E0B, light: 0xD97706)

    /// Working ring, finished unread dot, and clean health (`#4CB782` dark, `#2E9E68` light).
    public static let ok = adaptive(dark: 0x4CB782, light: 0x2E9E68)

    /// Failed session, error banner, and deletions (`#F87171` dark, `#DC2626` light).
    public static let err = adaptive(dark: 0xF87171, light: 0xDC2626)

    /// Muted green background for added diff lines.
    public static let diffAddBg = adaptive(
        dark: 0x4CB782,
        darkAlpha: 0.14,
        light: 0x2E9E68,
        lightAlpha: 0.12
    )

    /// Muted red background for removed diff lines.
    public static let diffDelBg = adaptive(
        dark: 0xF87171,
        darkAlpha: 0.14,
        light: 0xDC2626,
        lightAlpha: 0.11
    )

    // MARK: - Geometry

    public static let radiusSm: CGFloat = 6
    public static let radiusMd: CGFloat = 8
    public static let radiusLg: CGFloat = 12
    public static let controlHeight: CGFloat = 32
    public static let statusSlotSize: CGFloat = 14

    // MARK: - Typography

    public enum Typography {
        /// Screen title in navigation chrome (SF Pro).
        public static let screenTitle = Font.system(size: 20, weight: .semibold, design: .default)

        /// Sentence-case section heading with count (13.5pt SF Pro, never uppercase mono).
        public static let sectionLabel = Font.system(size: 13.5, weight: .regular, design: .default)

        /// Primary prose and list row headline (15pt SF Pro, normal weight even when active).
        public static let body = Font.system(size: 15, weight: .regular, design: .default)

        /// Emphasized card headline (15pt SF Pro medium).
        public static let headline = Font.system(size: 15, weight: .medium, design: .default)

        /// Secondary single-line description (13.5pt SF Pro).
        public static let secondary = Font.system(size: 13.5, weight: .regular, design: .default)

        /// Compact chrome caption and timestamp (12pt SF Pro).
        public static let caption = Font.system(size: 12, weight: .regular, design: .default)

        /// Compact 32pt control label (14pt SF Pro medium).
        public static let control = Font.system(size: 14, weight: .medium, design: .default)

        /// Monospace font strictly for code blocks (12.5pt SF Mono).
        public static let monoCode = Font.system(size: 12.5, weight: .regular, design: .monospaced)

        /// Monospace font strictly for file paths, branch names, and unified diff lines (12pt SF Mono).
        public static let monoPath = Font.system(size: 12, weight: .regular, design: .monospaced)

        /// Monospace font for compact numeric line numbers and diff +/- counters (11.5pt SF Mono).
        public static let monoCount = Font.system(size: 11.5, weight: .regular, design: .monospaced)
    }

    // MARK: - Helpers

    private static func adaptive(
        dark: UInt32,
        darkAlpha: CGFloat = 1.0,
        light: UInt32,
        lightAlpha: CGFloat = 1.0
    ) -> Color {
        Color(
            uiColor: UIColor { traits in
                if traits.userInterfaceStyle == .dark {
                    return uiColor(hex: dark, alpha: darkAlpha)
                } else {
                    return uiColor(hex: light, alpha: lightAlpha)
                }
            }
        )
    }

    private static func uiColor(hex: UInt32, alpha: CGFloat) -> UIColor {
        let r = CGFloat((hex >> 16) & 0xFF) / 255.0
        let g = CGFloat((hex >> 8) & 0xFF) / 255.0
        let b = CGFloat(hex & 0xFF) / 255.0
        return UIColor(red: r, green: g, blue: b, alpha: alpha)
    }
}

// MARK: - Calm Surface Modifiers

public struct CalmCardModifier: ViewModifier {
    private let fill: Color
    private let radius: CGFloat
    private let borderColor: Color

    public init(
        fill: Color = BeepTheme.sheet,
        radius: CGFloat = BeepTheme.radiusLg,
        borderColor: Color = BeepTheme.hairline
    ) {
        self.fill = fill
        self.radius = radius
        self.borderColor = borderColor
    }

    public func body(content: Content) -> some View {
        content
            .background(fill, in: RoundedRectangle(cornerRadius: radius, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: radius, style: .continuous)
                    .strokeBorder(borderColor, lineWidth: 1)
            )
    }
}

extension View {
    /// Applies Beep's flat hairline card treatment (zero glow, zero drop shadow, 1pt border).
    public func calmCard(
        fill: Color = BeepTheme.sheet,
        radius: CGFloat = BeepTheme.radiusLg,
        borderColor: Color = BeepTheme.hairline
    ) -> some View {
        modifier(CalmCardModifier(fill: fill, radius: radius, borderColor: borderColor))
    }
}

/// Sentence-case Calm section header with a subtle count right beside the title.
public struct CalmSectionHeader: View {
    private let title: String
    private let count: Int?

    public init(_ title: String, count: Int? = nil) {
        self.title = title
        self.count = count
    }

    public var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(title)
                .font(BeepTheme.Typography.sectionLabel)
                .foregroundStyle(BeepTheme.muted)

            if let count {
                Text("\(count)")
                    .font(BeepTheme.Typography.monoCount)
                    .foregroundStyle(BeepTheme.dim)
            }

            Spacer(minLength: 0)
        }
        .accessibilityElement(children: .combine)
    }
}

/// Deterministic monochrome project face tile computed from a project name.
public struct ProjectFaceView: View {
    private let name: String
    private let size: CGFloat

    public init(name: String, size: CGFloat = 24) {
        self.name = name
        self.size = size
    }

    private var glyph: String {
        let short = name.split(separator: "/").last.map(String.init) ?? name
        let trimmed = short.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let first = trimmed.first else { return "B" }
        return String(first).uppercased()
    }

    private var patternSeed: UInt64 {
        var hash: UInt64 = 14_695_981_039_346_656_037
        for byte in name.utf8 {
            hash ^= UInt64(byte)
            hash &*= 1_099_511_628_211
        }
        return hash
    }

    public var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: BeepTheme.radiusSm, style: .continuous)
                .fill(BeepTheme.elevated)

            Canvas { context, canvasSize in
                let step = canvasSize.width / 4
                let bits = patternSeed
                for row in 0..<2 {
                    for col in 0..<2 {
                        let bitIndex = row * 2 + col
                        if ((bits >> bitIndex) & 1) == 1 {
                            let rect = CGRect(
                                x: CGFloat(col) * step * 2,
                                y: CGFloat(row) * step * 2,
                                width: step * 2,
                                height: step * 2
                            )
                            context.fill(Path(rect), with: .color(BeepTheme.activePill.opacity(0.55)))
                        }
                    }
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: BeepTheme.radiusSm, style: .continuous))

            Text(glyph)
                .font(.system(size: max(10, size * 0.46), weight: .medium, design: .default))
                .foregroundStyle(BeepTheme.fg)
        }
        .frame(width: size, height: size)
        .overlay(
            RoundedRectangle(cornerRadius: BeepTheme.radiusSm, style: .continuous)
                .strokeBorder(BeepTheme.hairline, lineWidth: 1)
        )
        .accessibilityHidden(true)
    }
}
