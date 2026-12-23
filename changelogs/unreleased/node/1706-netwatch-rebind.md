### Fixed

- The node recovers by itself after a network change. If it could not reopen its network port at once, it stayed on a slow relay and kept losing the connection until restart. It now keeps retrying until the connection is back.
