BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS tasks (
    id INTEGER PRIMARY KEY, goal TEXT NOT NULL, criteria TEXT NOT NULL,
    path TEXT, base TEXT, body TEXT,
    revision INTEGER NOT NULL DEFAULT 0, epoch INTEGER NOT NULL DEFAULT 0,
    paused INTEGER NOT NULL DEFAULT 0, accepted INTEGER NOT NULL DEFAULT 0,
    reviewed INTEGER NOT NULL DEFAULT 0,
    CHECK ((path IS NULL) = (base IS NULL) AND (path IS NULL) = (body IS NULL))
);
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY, task INTEGER NOT NULL REFERENCES tasks(id),
    channel TEXT NOT NULL, author TEXT NOT NULL, body TEXT NOT NULL, revision INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS message_window ON messages(task,channel,id);
CREATE TABLE IF NOT EXISTS receipts (
    node TEXT PRIMARY KEY, task INTEGER NOT NULL REFERENCES tasks(id),
    channel TEXT NOT NULL, recipient TEXT NOT NULL, through INTEGER NOT NULL,
    consumed INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS acknowledged ON receipts(task,channel,recipient,through);
PRAGMA user_version=2;
COMMIT;
