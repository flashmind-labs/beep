import ActivityKit
import SwiftUI
import WidgetKit

@main
struct BeepLiveActivityBundle: WidgetBundle {
    var body: some Widget {
        BeepAgentLiveActivityWidget()
    }
}

struct BeepAgentLiveActivityWidget: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: BeepAgentAttributes.self) { context in
            BeepAgentLockScreenBanner(
                attributes: context.attributes,
                content: context.state
            )
            .activityBackgroundTint(BeepTheme.sheet)
            .activitySystemActionForegroundColor(BeepTheme.fg)
        } dynamicIsland: { context in
            DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    HStack(spacing: 6) {
                        StatusIndicator(state: context.state.state)
                        Text(context.attributes.projectName)
                            .font(BeepTheme.Typography.control)
                            .foregroundStyle(BeepTheme.fg)
                            .lineLimit(1)
                    }
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Text(context.attributes.machineName)
                        .font(BeepTheme.Typography.monoCount)
                        .foregroundStyle(BeepTheme.muted)
                        .lineLimit(1)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(context.state.headline)
                            .font(BeepTheme.Typography.secondary)
                            .foregroundStyle(BeepTheme.fg)
                            .lineLimit(1)

                        Text(context.state.detail)
                            .font(BeepTheme.Typography.monoPath)
                            .foregroundStyle(
                                context.state.state == .needsYou ? BeepTheme.needsYou : BeepTheme.muted
                            )
                            .lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            } compactLeading: {
                StatusIndicator(state: context.state.state)
            } compactTrailing: {
                Text(compactLabel(for: context.state))
                    .font(BeepTheme.Typography.caption)
                    .foregroundStyle(
                        context.state.state == .needsYou ? BeepTheme.needsYou : BeepTheme.muted
                    )
            } minimal: {
                StatusIndicator(state: context.state.state)
            }
        }
    }

    private func compactLabel(for state: BeepAgentAttributes.ContentState) -> String {
        if state.needsYouTotal > 0 {
            return "\(state.needsYouTotal) ask"
        }
        if state.workingTotal > 0 {
            return "\(state.workingTotal) run"
        }
        return "Beep"
    }
}
