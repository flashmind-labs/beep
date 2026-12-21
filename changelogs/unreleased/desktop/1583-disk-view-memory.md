### Fixed
- Desktop: move session pane view memory from WebView localStorage to disk (`view-memory.json`), migrate and clear old browser entries, stop persisting inline data-URL images, and un-forget reopened sessions so pane tabs stop disappearing.
- Desktop: store an optional `session_id` on session terminals so running terminals appear in their session's tabs even without local pane memory.
