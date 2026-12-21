-- Heffy crash reports. Only the six fields sent by the client are stored.
CREATE TABLE IF NOT EXISTS crash (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  report_id TEXT NOT NULL UNIQUE,
  app_version TEXT NOT NULL,
  os_build TEXT NOT NULL,
  arch TEXT NOT NULL,
  error_code TEXT NOT NULL,
  stack TEXT NOT NULL,
  received_at TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS crash_received_at ON crash (received_at);
