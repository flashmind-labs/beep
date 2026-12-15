import ActivityKit
import SwiftUI

/// ActivityKit payload shared between `Beep` and `BeepLiveActivityExtension`.
public struct BeepAgentAttributes: ActivityAttributes, Sendable {
    public struct ContentState: Codable, Hashable, Sendable {
        public var headline: String
        public var detail: String
        public var state: BeepIndicatorState
        public var needsYouTotal: Int
        public var workingTotal: Int

        public init(
            headline: String,
            detail: String,
            state: BeepIndicatorState,
            needsYouTotal: Int,
            workingTotal: Int
        ) {
            self.headline = headline
            self.detail = detail
            self.state = state
            self.needsYouTotal = needsYouTotal
            self.workingTotal = workingTotal
        }
    }

    public var sessionKey: String
    public var projectName: String
    public var machineName: String
    public var agent: String

    public init(
        sessionKey: String,
        projectName: String,
        machineName: String,
        agent: String
    ) {
        self.sessionKey = sessionKey
        self.projectName = projectName
        self.machineName = machineName
        self.agent = agent
    }
}

/// Calm Lock Screen Live Activity banner view shared by WidgetKit and SwiftUI Previews.
public struct BeepAgentLockScreenBanner: View {
    private let attributes: BeepAgentAttributes
    private let content: BeepAgentAttributes.ContentState

    public init(
        attributes: BeepAgentAttributes,
        content: BeepAgentAttributes.ContentState
    ) {
        self.attributes = attributes
        self.content = content
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                StatusIndicator(state: content.state)

                Text(attributes.projectName)
                    .font(BeepTheme.Typography.control)
                    .foregroundStyle(BeepTheme.fg)
                    .lineLimit(1)

                Text("· \(attributes.machineName)")
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(BeepTheme.muted)
                    .lineLimit(1)

                Spacer(minLength: 8)

                summaryCounter
            }

            Text(content.headline)
                .font(BeepTheme.Typography.body)
                .foregroundStyle(BeepTheme.fg)
                .lineLimit(2)

            HStack(spacing: 6) {
                if content.state == .needsYou {
                    Text("Needs you")
                        .font(BeepTheme.Typography.caption)
                        .foregroundStyle(BeepTheme.needsYou)
                    Text("·")
                        .foregroundStyle(BeepTheme.dim)
                }

                Text(content.detail)
                    .font(BeepTheme.Typography.monoPath)
                    .foregroundStyle(BeepTheme.muted)
                    .lineLimit(1)
            }
        }
        .padding(14)
        .background(BeepTheme.sheet)
    }

    @ViewBuilder
    private var summaryCounter: some View {
        if content.needsYouTotal > 0 {
            Text("\(content.needsYouTotal) needs you")
                .font(BeepTheme.Typography.caption)
                .foregroundStyle(BeepTheme.needsYou)
        } else if content.workingTotal > 1 {
            Text("\(content.workingTotal) working")
                .font(BeepTheme.Typography.caption)
                .foregroundStyle(BeepTheme.ok)
        } else {
            Text(attributes.agent)
                .font(BeepTheme.Typography.monoCount)
                .foregroundStyle(BeepTheme.dim)
        }
    }
}

/// Manages starting, updating, and ending the active Beep agent Live Activity.
@MainActor
public final class AgentLiveActivityCoordinator {
    public static let shared = AgentLiveActivityCoordinator()

    private init() {}

    public func sync(
        sessionKey: String,
        projectName: String,
        machineName: String,
        agent: String,
        headline: String,
        detail: String,
        state: BeepIndicatorState,
        needsYouTotal: Int,
        workingTotal: Int
    ) async {
        guard ActivityAuthorizationInfo().areActivitiesEnabled else {
            return
        }

        let contentState = BeepAgentAttributes.ContentState(
            headline: headline,
            detail: detail,
            state: state,
            needsYouTotal: needsYouTotal,
            workingTotal: workingTotal
        )
        let activityContent = ActivityContent(state: contentState, staleDate: nil)

        if let existing = Activity<BeepAgentAttributes>.activities.first {
            if existing.attributes.sessionKey == sessionKey {
                await existing.update(activityContent)
                return
            }
            await existing.end(nil, dismissalPolicy: .immediate)
        }

        let attributes = BeepAgentAttributes(
            sessionKey: sessionKey,
            projectName: projectName,
            machineName: machineName,
            agent: agent
        )
        _ = try? Activity<BeepAgentAttributes>.request(
            attributes: attributes,
            content: activityContent,
            pushType: nil
        )
    }

    public func endAll() async {
        for activity in Activity<BeepAgentAttributes>.activities {
            await activity.end(nil, dismissalPolicy: .immediate)
        }
    }
}
