DROP TRIGGER successful_job;

CREATE TRIGGER successful_job
AFTER UPDATE OF status ON jobs
FOR EACH ROW
WHEN (NEW.status = 'Success' OR NEW.status = 'RefsFailed')
BEGIN
    UPDATE notifications
    SET attempt = -1
    WHERE lorry_path = NEW.path AND sent = 0;
END;
