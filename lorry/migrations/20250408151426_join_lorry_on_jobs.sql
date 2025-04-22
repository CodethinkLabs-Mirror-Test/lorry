-- remove trigger that relies on the dropped columns
DROP TRIGGER notification;

-- remove an unused column
ALTER TABLE lorries DROP COLUMN last_run_error;

-- remove columns that duplicate data from the jobs table
ALTER TABLE lorries DROP COLUMN last_run_exit;
ALTER TABLE lorries DROP COLUMN last_status;
ALTER TABLE lorries DROP COLUMN last_kind;
ALTER TABLE lorries DROP COLUMN last_run;
ALTER TABLE lorries DROP COLUMN last_successful_run;

-- We replace the last_run and last_successful columns with references to the jobs table, but we
-- keep the last_attempted column because semantically that refers to an _attempt_ at mirroring
-- which might not result in a creation of a job (a failure might happen at git ls-files stage),
-- whereas last_run and last_successful_run run imply that a job was created.
ALTER TABLE lorries ADD COLUMN last_run_job_id INTEGER REFERENCES jobs(id);
ALTER TABLE lorries ADD COLUMN last_successful_job_id INTEGER REFERENCES jobs(id);

UPDATE lorries set last_run_job_id = (SELECT MAX(id) FROM jobs WHERE path = lorries.path);
UPDATE lorries set last_successful_job_id = (SELECT MAX(id) FROM jobs WHERE path = lorries.path AND status = 'Successful');

-- add the notification trigger back
CREATE TRIGGER notification
AFTER UPDATE OF last_run_job_id ON lorries
FOR EACH ROW
WHEN OLD.last_run_job_id IS NOT NULL
BEGIN
    INSERT INTO notifications (lorry_path, last_job, sent)
    SELECT NEW.path, NEW.last_run_job_id, 0
    WHERE (SELECT status FROM jobs WHERE id = OLD.last_run_job_id)
          IS NOT
          (SELECT status FROM jobs WHERE id = NEW.last_run_job_id);
END;
