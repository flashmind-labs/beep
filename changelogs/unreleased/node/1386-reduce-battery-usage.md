### Performance

- Linux node: watch only write and structural inotify events instead of `IN_OPEN`, stopping read-driven inotify queue overflows, repeated full sync scans, and excessive sync snapshot traffic to desktop clients.
