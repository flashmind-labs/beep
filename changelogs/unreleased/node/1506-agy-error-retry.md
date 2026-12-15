### Fixed

- Node: Antigravity (`agy`) turns that end with a transient or unrecognized API error code (such as `NOT_FOUND (code 404)`) now retry automatically every 5 seconds for up to 30 seconds (at least 3 attempts), skipping throttling, quota, auth, and invalid-request errors.
