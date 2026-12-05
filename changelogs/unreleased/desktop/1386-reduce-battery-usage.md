### Performance

- macOS, Windows, and Linux desktop: cut idle battery and CPU usage by moving spinner and live-thinking animations to GPU-composited opacity, keeping sidebar project paintings still after drawing, slowing pixel-art horizon beats, pausing animations and 1 s clocks when a window loses focus, pacing repeated sync view renders, dropping redundant raw sync IPC emits, and debouncing view cache writes to 15 s.
