-- Because sqlite does not support DROP CONSTRAINT: Rename old table,
-- create new table and copy over records.

-- Adds a new constraint to the existing warnings table for OnlyRefTags
ALTER TABLE warnings RENAME TO old_warnings;
CREATE TABLE warnings (
    id INTEGER PRIMARY KEY NOT NULL,
    job_id INTEGER NOT NULL,
    kind TEXT CHECK (kind IN ('NonMatchingRefSpecs', 'OnlyRefTags')) NOT NULL,
    message TEXT NOT NULL
);
INSERT INTO warnings SELECT * FROM old_warnings;
DROP TABLE old_warnings;

-- 20250103112357_warnings_job_id_index.sql
CREATE INDEX warnings_job_id ON warnings(job_id)
