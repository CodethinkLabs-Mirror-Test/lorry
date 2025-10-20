ALTER TABLE refs RENAME to refs_old;

CREATE TABLE refs (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL,
    name TEXT NOT NULL,
    UNIQUE (path, name)  
);

CREATE TABLE ref_state (
    id INTEGER PRIMARY KEY,
    job_id INTEGER NOT NULL,
    ref_id INTEGER NOT NULL,
    status TEXT CHECK (
    status IN (
        'FastForward',
        'ForcedUpdate',
        'Deleted',
        'NewRef',
        'Rejected',
        'NoPush')) NOT NULL,
    successful BOOLEAN NOT NULL,
    FOREIGN KEY (ref_id) REFERENCES refs(id),
    FOREIGN KEY (job_id) REFERENCES jobs(id)
);

-- This table contains many many rows and thus needs an index
CREATE INDEX idx_ref_state_ids ON ref_state(job_id, ref_id);

-- Move all unique refs from the refs_old table into the new one,
-- duplicates are ignored.
INSERT OR IGNORE INTO refs (path, name)
SELECT
    jobs.path,
    refs_old.name
FROM refs_old
LEFT JOIN jobs ON (jobs.id = refs_old.job_id);
