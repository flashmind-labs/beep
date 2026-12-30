### Changed

- Node: Coding agents recognize `beep://model/<harness>/<model>` mentions from the `@` menu so they pass exact harness and model IDs directly to `review` and `start_agent` without calling `harness_info`, and session auto-titles strip `beep://` mention URLs (#1927).
