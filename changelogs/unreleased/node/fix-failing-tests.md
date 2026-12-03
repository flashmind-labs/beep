### Fixed

- Node: on machines with many tools (seen on macOS), another machine's
  details (OS, tools, sign-ins) now appear in the machine list. Before,
  its status check was cancelled after 5 seconds and never finished.
- Node: agents that ask to run a command on their own machine by its id
  are refused again with the "run it here" message instead of "No machine
  called".
