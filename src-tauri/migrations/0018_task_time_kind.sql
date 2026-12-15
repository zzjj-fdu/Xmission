ALTER TABLE tasks ADD COLUMN time_kind TEXT NOT NULL DEFAULT 'auto' CHECK(time_kind IN ('auto','event','deadline'));
