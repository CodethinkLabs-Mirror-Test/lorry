-- Add migration script here
CREATE INDEX job_maintenance ON jobs (path, started, kind);
