-- This query cannot be ran as part of the previous migration because all
-- migrations with the migrate! macro are ran as part of a transaction.
--
-- Move all of the old ref data into the new ref_state tracking table
-- discarding the extra message lines.
INSERT INTO ref_state
    (job_id, ref_id, status, successful)
SELECT
    job_id,
    (SELECT id FROM refs WHERE name = refs_old.name AND path = jobs.path),
    CASE
        WHEN SUBSTR(message, 1, 1) = ' ' THEN 'FastForward'
        WHEN SUBSTR(message, 1, 1) = '+' THEN 'ForcedUpdate'
        WHEN SUBSTR(message, 1, 1) = '-' THEN 'Deleted'
        WHEN SUBSTR(message, 1, 1) = '*' THEN 'NewRef'
        WHEN SUBSTR(message, 1, 1) = '!' THEN 'Rejected'
        WHEN SUBSTR(message, 1, 1) = '=' THEN 'NoPush'
        ELSE 'NoPush' -- RawFiles have a free form string unfortunately, we do not care since they only have one ref.
    END,
    successful
FROM refs_old
INNER JOIN jobs ON refs_old.job_id = jobs.id;

-- The refs old table may now be safely dropped and the user should
-- run the VACUUM; statement to clean up the old data. The size of
-- the sqlite will then be reduced considerably.
DROP TABLE refs_old;
