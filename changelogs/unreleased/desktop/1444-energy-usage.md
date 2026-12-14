### Performance

- Desktop: hidden, minimized, and background-Space windows pause updates, GPU compositing, and global event delivery until visible, while keeping 60 FPS animations in the active window.
- Desktop: the quick-access tray bar window is created on first open instead of running a hidden WebView in the background after launch.
- macOS: window glass effects follow active window state to reduce idle GPU and battery usage.
