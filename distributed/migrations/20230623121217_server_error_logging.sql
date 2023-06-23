-- Add a table that stores logs of errors in a cenrtal location, both internal (i.e from the controller) and external (from workers)
-- This will be queries by monitoring systems to get an idea of system health


CREATE TABLE errors(
    id INT NOT NULL,
    error TEXT NOT NULL,
    occurred_at INT NOT NULL,
    for_lorry TEXT,
    PRIMARY KEY (id)
)