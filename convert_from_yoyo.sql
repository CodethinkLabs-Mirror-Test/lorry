CREATE TABLE _sqlx_migrations (
    version BIGINT PRIMARY KEY,
    description TEXT NOT NULL,
    installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    success BOOLEAN NOT NULL,
    checksum BLOB NOT NULL,
    execution_time BIGINT NOT NULL
);

INSERT INTO _sqlx_migrations (version, description,                 installed_on,           success,checksum,                                                                                       execution_time) 
                    VALUES (20230328145738, "initial table creation",CURRENT_TIMESTAMP,   true, X'F30434AC69DA781C30549D3DC17D5C1BF236F85580D216F755E432D2981B2CA723EC8EDCCB911C117C0C7D9E2E6F02C4',       9163372);


-- Drop yoyo-specific tables, since it is no longer managing this DB
DROP TABLE yoyo_lock;
DROP TABLE _yoyo_log;
DROP TABLE _yoyo_version;
DROP TABLE _yoyo_migration;