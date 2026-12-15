### Fixed

- Desktop: the Device tab now attaches directly to a listed running device without blocking on background refreshes, keeps its fallback view across window hide and show, renders static Android video frames without hitting a 5-second timeout reset, and stops `adb track-devices` processes on exit.
