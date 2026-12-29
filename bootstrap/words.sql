-- Run sqlite3 reviewed.db < bootstrap/words.sql in a fresh output directory.
.bail on
ATTACH '1892-words.sqlite' AS words;
BEGIN;
CREATE TABLE words.metadata AS SELECT scope, revision, work, edition FROM main.metadata;
CREATE TABLE words.occurrence(word TEXT, ordinal INTEGER, spans TEXT NOT NULL, PRIMARY KEY(word,ordinal)) WITHOUT ROWID;
INSERT INTO words.occurrence
SELECT e.key, hit.key + 1, hit.value
FROM main.evidence AS e, json_each(e.record) AS hit
WHERE e.kind = 'token';
COMMIT;
DETACH words;
