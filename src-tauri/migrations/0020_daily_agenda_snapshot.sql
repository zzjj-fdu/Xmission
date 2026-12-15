CREATE TABLE daily_agenda_snapshot (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    day TEXT NOT NULL,
    generated_at_ms INTEGER NOT NULL,
    entries TEXT NOT NULL
);
