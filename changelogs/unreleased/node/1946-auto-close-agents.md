### Changed

- An agent started by another agent now closes one minute after its answer reaches the parent, if it has nothing left to do. A message from the parent opens it again with its conversation. Agents that cannot resume a conversation stay open.
- Closing a working child agent from an app now marks it "Stopped by you" and tells the parent.
