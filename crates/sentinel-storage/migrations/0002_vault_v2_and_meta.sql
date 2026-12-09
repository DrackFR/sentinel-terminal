CREATE TABLE storage_meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) WITHOUT ROWID;

CREATE TABLE byok_vault_key (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    key_id INTEGER NOT NULL CHECK (key_id BETWEEN 1 AND 4294967295),
    kdf_id INTEGER NOT NULL CHECK (kdf_id BETWEEN 1 AND 65535),
    salt BLOB NOT NULL CHECK (length(salt) = 16),
    check_tag BLOB CHECK (check_tag IS NULL OR length(check_tag) = 32),
    seals INTEGER NOT NULL DEFAULT 0 CHECK (seals >= 0),
    created_at TEXT NOT NULL
);

INSERT INTO byok_vault_key (id, key_id, kdf_id, salt, check_tag, seals, created_at)
    SELECT 1, 1, 1, salt, NULL, (SELECT count(*) FROM byok_vault), strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
    FROM byok_vault_kdf;

DROP TABLE byok_vault_kdf;

ALTER TABLE byok_vault ADD COLUMN format INTEGER NOT NULL DEFAULT 1 CHECK (format IN (1, 2));
ALTER TABLE byok_vault ADD COLUMN key_id INTEGER NOT NULL DEFAULT 1;

CREATE TABLE byok_vault_nonce (
    key_id INTEGER NOT NULL,
    nonce BLOB NOT NULL CHECK (length(nonce) = 12),
    PRIMARY KEY (key_id, nonce)
) WITHOUT ROWID;

INSERT INTO byok_vault_nonce (key_id, nonce) SELECT 1, nonce FROM byok_vault;

CREATE TABLE byok_vault_quarantine (
    provider_id TEXT NOT NULL,
    key_name TEXT NOT NULL,
    format INTEGER NOT NULL,
    key_id INTEGER NOT NULL,
    nonce BLOB NOT NULL,
    ciphertext BLOB NOT NULL,
    original_updated_at TEXT NOT NULL,
    quarantined_at TEXT NOT NULL,
    reason TEXT NOT NULL CHECK (reason IN ('authentication_failed', 'invalid_utf8'))
);
