DROP TRIGGER notification;
DROP TRIGGER failed_job;
DROP TRIGGER successful_job;
ALTER TABLE notifications DROP COLUMN attempt;
ALTER TABLE lorries ADD COLUMN consecutive_failed_attempts INTEGER NOT NULL DEFAULT 0;
UPDATE lorries SET consecutive_failed_attempts = 0 WHERE consecutive_failed_attempts IS NULL;

CREATE TABLE notification_threshold (
    threshold INTEGER NOT NULL
);

CREATE TRIGGER failed_job
AFTER UPDATE OF status on jobs
FOR EACH ROW
WHEN (NEW.status = 'Failed' AND NEW.kind = 'Mirror')
BEGIN
    UPDATE lorries
    SET consecutive_failed_attempts = consecutive_failed_attempts + 1
    WHERE path = NEW.path;
END;

CREATE TRIGGER successful_job
AFTER UPDATE OF status on jobs
FOR EACH ROW
WHEN ((NEW.status = 'Successful' OR NEW.status = 'RefsFailed') AND NEW.kind = 'Mirror')
BEGIN
    UPDATE lorries
    SET consecutive_failed_attempts = 0
    WHERE path = NEW.path;
END;

CREATE TRIGGER notification
AFTER UPDATE OF consecutive_failed_attempts ON lorries
FOR EACH ROW
WHEN
  (NEW.consecutive_failed_attempts = (SELECT threshold FROM notification_threshold)
    OR (NEW.consecutive_failed_attempts = 0 AND OLD.consecutive_failed_attempts > (SELECT threshold FROM notification_threshold)))
BEGIN
    INSERT INTO notifications 
    (lorry_path, last_job, sent) 
    VALUES (NEW.path, OLD.running_job, false);
END;
