# Review: changes, logs, Postgres and kept tables

(being written; tests are in the worktree /home/user/wt/review: `nql-changes/src/tests/review.rs`,
`nql-postgres/tests/streamrev.rs`)

Confirmed so far. Area A: torn tail then restart is misread by a follower; `raw: true` stops early; a
second writer's `begin` destroys the first's log; a descending sort's place cannot be read back; enum and
type names with spaces; deep values.
Area B: resuming with > 10,000 messages between the slot and the position never reads on (says it is caught up);
an update that leaves a TOASTed value unchanged ends a followed query; an error value (date infinity) is
worded one way in the first rows and another in the stream, so a row without a key cannot be removed
(this is also `every_type_reads_as_it_reads`: 1b9bee1 reworded decode.rs, not log/text.rs); equal keys of rows that differ
(1.0/1.00, {} / {"a":null}); box[]; ids over 2704 bytes in Postgres.
`a_killed_apply…`: SQLite is opened read-only, which cannot roll back the journal of a killed writer.
