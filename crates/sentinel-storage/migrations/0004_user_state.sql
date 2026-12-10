-- Core navigation batch F: host-owned user state (workspaces, alerts, notes, command history).
-- A namespaced JSON key-value store written only by the host (Rule S4).
CREATE TABLE user_state (
    ns TEXT NOT NULL CHECK (length(ns) BETWEEN 1 AND 64),
    key TEXT NOT NULL CHECK (length(key) BETWEEN 1 AND 256),
    value_json TEXT NOT NULL CHECK (json_valid(value_json)),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (ns, key)
) WITHOUT ROWID;
