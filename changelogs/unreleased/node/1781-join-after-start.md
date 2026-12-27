### Fixed

- On Linux, macOS and Windows, `beep-node mesh join` now works when the desktop that made the ticket has only just started. Before, it could fail with "No addressing information available".
- On Linux, macOS and Windows, `beep-node mesh join` no longer ends in "timed out" after the ticket is used up when the desktop that made it was slow to be found.
- On Linux, macOS and Windows, running `beep-node mesh join` again while the first run is still at work now waits for it and says the node already belongs to a mesh, instead of "ticket not valid".
