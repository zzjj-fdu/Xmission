CREATE TABLE IF NOT EXISTS canvas_sync_bindings (
    binding TEXT PRIMARY KEY,
    epoch INTEGER NOT NULL,
    initialized INTEGER NOT NULL DEFAULT 0,
    last_slot TEXT,
    lease TEXT,
    lease_until INTEGER NOT NULL DEFAULT 0,
    retry_after INTEGER NOT NULL DEFAULT 0,
    last_attempt INTEGER,
    last_success INTEGER,
    last_error TEXT,
    folder_id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS canvas_sync_tasks (
    binding TEXT NOT NULL, course_id TEXT NOT NULL, remote_id TEXT NOT NULL,
    task_id TEXT, title TEXT NOT NULL, deadline TEXT, submitted INTEGER NOT NULL,
    PRIMARY KEY(binding, course_id, remote_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_active (id INTEGER PRIMARY KEY CHECK(id=1),binding TEXT);
CREATE TABLE IF NOT EXISTS canvas_sync_courses (
    binding TEXT NOT NULL, remote_id TEXT NOT NULL, name TEXT NOT NULL,
    period TEXT NOT NULL, metadata TEXT NOT NULL, PRIMARY KEY(binding,remote_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_coverage (
    binding TEXT NOT NULL, course_id TEXT NOT NULL, files_complete INTEGER NOT NULL,
    files_baselined INTEGER NOT NULL, files_status INTEGER, unavailable_file_ids TEXT NOT NULL,
    PRIMARY KEY(binding,course_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_events (
    binding TEXT NOT NULL, course_id TEXT NOT NULL, remote_id TEXT NOT NULL,
    title TEXT NOT NULL, starts_at TEXT NOT NULL, ends_at TEXT NOT NULL, location TEXT,
    PRIMARY KEY(binding, course_id, remote_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_calendar (
    binding TEXT NOT NULL, context_code TEXT NOT NULL, remote_id TEXT NOT NULL,
    title TEXT NOT NULL, starts_at TEXT NOT NULL, ends_at TEXT NOT NULL, location TEXT,
    all_day INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(binding,context_code,remote_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_calendar_retired (
    binding TEXT NOT NULL, context_code TEXT NOT NULL, remote_id TEXT NOT NULL,
    PRIMARY KEY(binding,context_code,remote_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_schedule_hidden (
    binding TEXT NOT NULL, context_code TEXT NOT NULL, remote_id TEXT NOT NULL,
    PRIMARY KEY(binding,context_code,remote_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_schedule_preferences (
    binding TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS canvas_sync_schedule_receipts (
    binding TEXT PRIMARY KEY, partial INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS canvas_sync_files (
    id TEXT PRIMARY KEY, binding TEXT NOT NULL, course_id TEXT NOT NULL,
    remote_id TEXT NOT NULL, revision TEXT NOT NULL, name TEXT NOT NULL,
    category TEXT NOT NULL, course_name TEXT NOT NULL, size INTEGER NOT NULL,
    path TEXT, state TEXT NOT NULL DEFAULT 'pending', error TEXT,
    retry_after INTEGER NOT NULL DEFAULT 0, silent INTEGER NOT NULL DEFAULT 0,
    UNIQUE(binding, course_id, remote_id, revision)
);
CREATE TABLE IF NOT EXISTS canvas_sync_file_assignments (
    file_id TEXT NOT NULL, assignment_id TEXT NOT NULL,
    PRIMARY KEY(file_id, assignment_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_file_events (
    file_id TEXT NOT NULL, event_id TEXT NOT NULL, PRIMARY KEY(file_id,event_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_assignment_dirs (
    binding TEXT NOT NULL, course_id TEXT NOT NULL, assignment_id TEXT NOT NULL,
    course_label TEXT NOT NULL, assignment_label TEXT NOT NULL,
    PRIMARY KEY(binding,course_id,assignment_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_planner (
    binding TEXT NOT NULL, planner_key TEXT NOT NULL, course_id TEXT,
    task_id TEXT NOT NULL, due_at TEXT NOT NULL, title TEXT NOT NULL,
    PRIMARY KEY(binding,planner_key)
);
CREATE TABLE IF NOT EXISTS canvas_sync_material_placements (
    file_id TEXT NOT NULL, assignment_id TEXT NOT NULL,
    PRIMARY KEY(file_id,assignment_id)
);
CREATE TABLE IF NOT EXISTS canvas_sync_notices (
    id TEXT PRIMARY KEY, binding TEXT NOT NULL, kind TEXT NOT NULL,
    title TEXT NOT NULL, task_id TEXT, course_id TEXT, paths TEXT NOT NULL DEFAULT '[]',
    acknowledged INTEGER NOT NULL DEFAULT 0, created_at INTEGER NOT NULL, expires_at INTEGER,
    UNIQUE(binding, kind, id)
);
CREATE INDEX IF NOT EXISTS canvas_sync_notice_pending
    ON canvas_sync_notices(binding, acknowledged, created_at);
