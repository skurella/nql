CREATE TABLE IF NOT EXISTS queryrun (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at       TEXT    NOT NULL DEFAULT (datetime('now')),
    query            TEXT    NOT NULL,
    result_json      TEXT,
    error_kind       TEXT,
    error_message    TEXT,
    error_span_start INTEGER,
    error_span_end   INTEGER,
    git_sha          TEXT,
    ip               TEXT,
    user_agent       TEXT,
    client_id        TEXT,
    feedback         TEXT
);
