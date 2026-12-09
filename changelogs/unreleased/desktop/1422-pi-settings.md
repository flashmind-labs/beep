### Added

- Desktop and phone: Settings > Agents > pi has pi defaults shared by every machine: provider and model, thinking level, tools, theme, hiding thinking blocks and packages. Each setting is shared on its own, so a change on one machine reaches the others without overwriting the rest (#1422).

### Changed

- Desktop: the first machine to save a pi setting sets it for the mesh. A machine paired later takes the mesh's value for each setting the mesh holds, and keeps its own for the rest (#1422).
