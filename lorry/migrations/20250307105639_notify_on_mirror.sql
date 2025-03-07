DROP TRIGGER notification;
DROP TRIGGER successful_job;
DROP TRIGGER failed_job;

CREATE TRIGGER notification
AFTER UPDATE OF last_status ON lorries
FOR EACH ROW
WHEN (NEW.last_status != OLD.last_status AND OLD.last_status != 'None' AND NEW.kind = OLD.kind)
BEGIN
    INSERT INTO notifications
    (lorry_path, last_job, sent)
    VALUES (NEW.path, OLD.running_job, false);
END;


CREATE TRIGGER failed_job
AFTER UPDATE OF status on jobs
FOR EACH ROW
WHEN (NEW.status = 'Failed' and OLD.kind = NEW.kind)
BEGIN
    UPDATE notifications
    SET attempt = attempt + 1
    WHERE lorry_path = NEW.path AND sent = 0;
END;

CREATE TRIGGER successful_job
AFTER UPDATE of status on jobs
FOR EACH ROW
WHEN (NEW.status = 'Success' OR NEW.status = 'RefsFailed' and OLD.kind = NEW.kind)
BEGIN
    UPDATE notifications
    SET attempt = 0
    WHERE lorry_path = NEW.path AND sent = 0;
END;
