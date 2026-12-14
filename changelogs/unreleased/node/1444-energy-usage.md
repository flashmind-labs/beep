### Performance

- Node: sync scanning exits early before walking or hashing files when `.beep-sync` and previously synced files are missing, and waits on filesystem events instead of polling retries while a folder is watched.
