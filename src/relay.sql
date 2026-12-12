-- Only the run lock and outcome survive a view. This never authorizes a restart.
BEGIN IMMEDIATE;
CREATE TABLE IF NOT EXISTS paired_runs (
    task INTEGER PRIMARY KEY REFERENCES tasks(id),
    run TEXT NOT NULL,
    epoch INTEGER NOT NULL,
    expires INTEGER NOT NULL,
    step INTEGER NOT NULL CHECK(step BETWEEN 1 AND 6),
    state TEXT NOT NULL CHECK(state IN ('running', 'ready', 'stopped', 'limit', 'unclear', 'unchanged'))
);
PRAGMA user_version=3;
COMMIT;
