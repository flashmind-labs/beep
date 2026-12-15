import SwiftUI
import UIKit

@main
struct BeepApp: App {
    @State private var store = BeepStore()

    init() {
        Self.configureSystemChrome()
    }

    var body: some Scene {
        WindowGroup {
            RootTabView(store: store)
                .preferredColorScheme(store.appearanceMode.colorScheme)
        }
    }

    @MainActor
    private static func configureSystemChrome() {
        let navAppearance = UINavigationBarAppearance()
        navAppearance.configureWithDefaultBackground()
        UINavigationBar.appearance().standardAppearance = navAppearance
        UINavigationBar.appearance().scrollEdgeAppearance = navAppearance

        let tabAppearance = UITabBarAppearance()
        tabAppearance.configureWithDefaultBackground()
        UITabBar.appearance().standardAppearance = tabAppearance
        UITabBar.appearance().scrollEdgeAppearance = tabAppearance
    }
}
