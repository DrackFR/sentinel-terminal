CREATE TABLE watchlists (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE
);

CREATE TABLE watchlist_items (
    watchlist_id INTEGER NOT NULL REFERENCES watchlists(id) ON DELETE CASCADE,
    canonical_id TEXT NOT NULL,
    id_type TEXT NOT NULL CHECK (id_type IN ('figi', 'opendata')),
    PRIMARY KEY (watchlist_id, id_type, canonical_id)
);

CREATE TABLE workspace_layouts (
    name TEXT NOT NULL,
    profile TEXT NOT NULL CHECK (profile IN ('16:9', '32:9')),
    layout_json TEXT NOT NULL CHECK (json_valid(layout_json)),
    PRIMARY KEY (name, profile)
);

CREATE TABLE ingestion_jobs (
    job_id TEXT PRIMARY KEY NOT NULL,
    provider_id TEXT NOT NULL,
    status TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE provider_entitlements (
    provider_id TEXT NOT NULL,
    entitlement TEXT NOT NULL,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    PRIMARY KEY (provider_id, entitlement)
);

CREATE TABLE byok_vault_kdf (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    salt BLOB NOT NULL CHECK (length(salt) = 16)
);

CREATE TABLE byok_vault (
    provider_id TEXT NOT NULL,
    key_name TEXT NOT NULL,
    nonce BLOB NOT NULL CHECK (length(nonce) = 12),
    ciphertext BLOB NOT NULL CHECK (length(ciphertext) >= 16),
    updated_at TEXT NOT NULL,
    PRIMARY KEY (provider_id, key_name)
);
