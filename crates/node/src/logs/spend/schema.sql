-- A new file gets a new epoch: a caller's cursor into another starts over.
-- `revision` is the last number given to a session.
CREATE TABLE meta (epoch TEXT NOT NULL, revision INTEGER NOT NULL);
-- One row for each log file or database read.
CREATE TABLE sources (
    key INTEGER PRIMARY KEY,
    path TEXT NOT NULL UNIQUE,
    agent TEXT NOT NULL,
    -- How far it was read, as JSON.
    state TEXT NOT NULL
);
CREATE TABLE sessions (
    key INTEGER PRIMARY KEY,
    agent TEXT NOT NULL,
    -- The agent's own id for the session.
    id TEXT NOT NULL,
    -- The number of its latest change.
    revision INTEGER NOT NULL DEFAULT 0,
    UNIQUE(agent, id)
);
CREATE INDEX sessions_revision ON sessions(revision);
-- What a source says of a session beside its hours.
CREATE TABLE parts (
    source INTEGER NOT NULL REFERENCES sources(key),
    session INTEGER NOT NULL REFERENCES sessions(key),
    cwd TEXT NOT NULL,
    -- The undated balance, as JSON.
    historical TEXT,
    PRIMARY KEY (source, session)
) WITHOUT ROWID;
CREATE INDEX parts_session ON parts(session);
-- What a source says a session spent in an hour with a model.
CREATE TABLE spent (
    source INTEGER NOT NULL REFERENCES sources(key),
    session INTEGER NOT NULL REFERENCES sessions(key),
    -- Unix seconds at the start of the hour.
    hour INTEGER NOT NULL,
    model TEXT NOT NULL,
    billing TEXT NOT NULL,
    input INTEGER NOT NULL,
    output INTEGER NOT NULL,
    cache_read INTEGER NOT NULL,
    cache_write INTEGER NOT NULL,
    cache_write_long INTEGER NOT NULL,
    cost_usd REAL NOT NULL,
    unpriced INTEGER NOT NULL,
    PRIMARY KEY (source, session, hour, model, billing)
) WITHOUT ROWID;
CREATE INDEX spent_session ON spent(session, hour);
-- The rows a newer price table may price.
CREATE INDEX spent_unpriced ON spent(model) WHERE unpriced > 0;
