ALTER TABLE lorries DROP last_attempted;
ALTER TABLE lorries DROP disk_usage;
ALTER TABLE lorries DROP last_run_error;

DROP TABLE time;
DROP TABLE running_queue;