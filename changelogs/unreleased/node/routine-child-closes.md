### Changed

- A routine that runs in its own thread now closes that thread once the run finishes and its chat has the result, so finished routines no longer stay under Running. The next run opens the same thread again.
