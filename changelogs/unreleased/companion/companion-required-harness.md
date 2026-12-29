### Added

- Companion: `machine_status` lists the coding agents a machine can start, in `harnesses`.
- Companion: `harness_info` and `beep-companion harnesses` take a `search`, to find one model among hundreds.

### Changed

- Companion: `start_agent` and `beep-companion start` now require `project`, `harness` and `model`. Pass `default` as the model to use the harness's own default. Agents start only in projects, so `cwd` is gone. When a project is missing, the error says how to add it.
- Companion: `review` of a project now requires `harness` and `model`, and no longer takes `cwd`. A review of a session is as before.
- Companion: `projects_create`, `projects_clone` and `projects_import` now require the machines to use, so Beep no longer picks one for you.
- Companion: `harness_info` now requires `machine`. The command is `beep-companion harnesses <machine> <harness>`.
