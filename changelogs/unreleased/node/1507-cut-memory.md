### Performance

- Cut `beep-node` memory, thread, open-file, and startup CPU usage by opening Git repositories on demand, evicting idle project sync state to disk, capping concurrent sync scans and model catalog probes, storing digest-only snapshot baselines, tightening transcript and image caches, bounding Tokio thread pools, and running `beep-node mcp` on a single-threaded runtime.
