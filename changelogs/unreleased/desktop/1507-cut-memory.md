### Performance

- Cut desktop memory, thread, open-file, and startup CPU usage across macOS, Windows, and Linux by opening Git repositories on demand, evicting idle project sync state to disk, capping concurrent startup scans and model probes, bounding Tokio thread pools, unloading idle local dictation weights, tightening backend snapshot and media caches, deferring palette indexing until opened, and trimming off-screen WebKit DOM, diff, and transcript caches.
