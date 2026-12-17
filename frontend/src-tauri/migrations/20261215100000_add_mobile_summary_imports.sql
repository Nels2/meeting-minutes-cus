CREATE TABLE mobile_summary_imports (
    meeting_id TEXT PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE,
    source_updated_at TEXT NOT NULL,
    imported_result_hash TEXT NOT NULL
);
