-- SPEC-0025 §4.4.2: Point-in-time SQLite Entity Master ("Rosetta Stone").
-- Timestamps are RFC 3339 UTC TEXT; states are 'verified' | 'pending' | 'rejected'.

CREATE TABLE rosetta_meta (
  id INTEGER PRIMARY KEY CHECK (id = 1),
  generation INTEGER NOT NULL CHECK (generation >= 0)
);
INSERT INTO rosetta_meta (id, generation) VALUES (1, 0);

-- Immutable identity keys (insert-only). Version tables reference them, so foreign keys never point at a versioned row.
CREATE TABLE rosetta_instrument_keys (
  canonical_figi TEXT PRIMARY KEY CHECK (length(canonical_figi) = 12),
  first_known_at TEXT NOT NULL,
  generation INTEGER NOT NULL
);

CREATE TABLE rosetta_instrument_versions (
  version_id INTEGER PRIMARY KEY,
  canonical_figi TEXT NOT NULL REFERENCES rosetta_instrument_keys(canonical_figi),
  exchange_figi TEXT CHECK (exchange_figi IS NULL OR length(exchange_figi) = 12),
  composite_figi TEXT CHECK (composite_figi IS NULL OR length(composite_figi) = 12),
  share_class_figi TEXT CHECK (share_class_figi IS NULL OR length(share_class_figi) = 12),
  name TEXT,
  security_type TEXT,
  security_type2 TEXT,
  isin TEXT,
  cusip TEXT,
  sedol TEXT,
  exchange_mic TEXT,
  currency TEXT,
  asset_class TEXT CHECK (asset_class IS NULL OR asset_class IN ('EQ','ETF','IDX','CUR','CMD','FUT','BND','OPT')),
  issuer_lei TEXT,
  issuer_open_data_id TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  source_provider TEXT NOT NULL,
  known_at TEXT NOT NULL,
  superseded_known_at TEXT,
  generation INTEGER NOT NULL,
  superseded_generation INTEGER,
  CHECK (COALESCE(composite_figi, exchange_figi) IS NOT NULL),
  CHECK (canonical_figi = COALESCE(composite_figi, exchange_figi)),
  CHECK (superseded_known_at IS NULL OR superseded_known_at > known_at)
);
CREATE UNIQUE INDEX rosetta_instrument_one_current ON rosetta_instrument_versions (canonical_figi)
  WHERE superseded_known_at IS NULL;
CREATE INDEX rosetta_instrument_versions_pit ON rosetta_instrument_versions (canonical_figi, known_at);

CREATE TABLE rosetta_aliases (
  version_id INTEGER PRIMARY KEY,
  lineage INTEGER NOT NULL,
  namespace TEXT NOT NULL,
  symbol TEXT NOT NULL,
  canonical_figi TEXT NOT NULL REFERENCES rosetta_instrument_keys(canonical_figi),
  valid_from TEXT NOT NULL,
  valid_to TEXT,
  known_at TEXT NOT NULL,
  superseded_known_at TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  evidence TEXT NOT NULL,
  confidence REAL CHECK (confidence IS NULL OR (confidence >= 0 AND confidence <= 1)),
  source_provider TEXT NOT NULL,
  generation INTEGER NOT NULL,
  superseded_generation INTEGER,
  CHECK (valid_to IS NULL OR valid_to > valid_from),
  CHECK (superseded_known_at IS NULL OR superseded_known_at > known_at),
  CHECK ((superseded_known_at IS NULL) = (superseded_generation IS NULL)),
  CHECK (state <> 'verified' OR confidence IS NULL),
  CHECK (namespace NOT IN ('isin','cusip','sedol')),
  CHECK (
    (namespace NOT GLOB 'isin:*' AND namespace NOT GLOB 'cusip:*' AND namespace NOT GLOB 'sedol:*')
    OR (substr(namespace, instr(namespace, ':') + 1) IN ('US','BZ','LN','GR','FP','CN','JP','HK','AU','NA'))
  )
);
CREATE INDEX rosetta_aliases_lookup ON rosetta_aliases (namespace, symbol, valid_from, known_at);
CREATE INDEX rosetta_aliases_symbol ON rosetta_aliases (symbol);
CREATE INDEX rosetta_aliases_generation ON rosetta_aliases (generation);
CREATE INDEX rosetta_aliases_superseded_generation ON rosetta_aliases (superseded_generation);
CREATE UNIQUE INDEX rosetta_aliases_one_current_per_lineage ON rosetta_aliases (lineage)
  WHERE superseded_known_at IS NULL;
CREATE UNIQUE INDEX rosetta_aliases_one_open_verified ON rosetta_aliases (namespace, symbol)
  WHERE superseded_known_at IS NULL AND valid_to IS NULL AND state = 'verified';

CREATE TABLE rosetta_entity_keys (
  entity_key INTEGER PRIMARY KEY,
  first_known_at TEXT NOT NULL,
  generation INTEGER NOT NULL
);

CREATE TABLE rosetta_entity_versions (
  version_id INTEGER PRIMARY KEY,
  entity_key INTEGER NOT NULL REFERENCES rosetta_entity_keys(entity_key),
  open_data_id TEXT,
  lei TEXT,
  cnpj TEXT,
  cvm_code TEXT,
  sec_cik TEXT,
  legal_name TEXT NOT NULL,
  jurisdiction TEXT,
  registration_status TEXT,
  state TEXT NOT NULL CHECK (state IN ('verified','pending','rejected')),
  known_at TEXT NOT NULL,
  superseded_known_at TEXT,
  generation INTEGER NOT NULL,
  superseded_generation INTEGER,
  CHECK (superseded_known_at IS NULL OR superseded_known_at > known_at),
  CHECK (open_data_id IS NOT NULL OR lei IS NOT NULL)
);
CREATE UNIQUE INDEX rosetta_entity_one_current ON rosetta_entity_versions (entity_key)
  WHERE superseded_known_at IS NULL;
CREATE UNIQUE INDEX rosetta_entity_current_lei ON rosetta_entity_versions (lei)
  WHERE superseded_known_at IS NULL AND lei IS NOT NULL;
CREATE UNIQUE INDEX rosetta_entity_current_open_data_id ON rosetta_entity_versions (open_data_id)
  WHERE superseded_known_at IS NULL AND open_data_id IS NOT NULL;

CREATE TABLE rosetta_revalidation (
  subject_kind TEXT NOT NULL CHECK (subject_kind IN ('instrument','alias_lineage','entity','screening')),
  subject_key TEXT NOT NULL,
  last_validated_at TEXT NOT NULL,
  PRIMARY KEY (subject_kind, subject_key)
);

CREATE TABLE rosetta_parent_links (
  child_lei TEXT NOT NULL,
  level TEXT NOT NULL CHECK (level IN ('direct','ultimate')),
  parent_lei TEXT,
  reporting_exception TEXT,
  known_at TEXT NOT NULL,
  generation INTEGER NOT NULL,
  PRIMARY KEY (child_lei, level, known_at),
  CHECK (parent_lei IS NULL OR reporting_exception IS NULL)
);

CREATE TABLE rosetta_screenings (
  id INTEGER PRIMARY KEY,
  subject_kind TEXT NOT NULL CHECK (subject_kind IN ('lei','opendata')),
  subject_id TEXT NOT NULL,
  outcome TEXT NOT NULL CHECK (outcome IN ('sanctioned','pep','no_deterministic_hit')),
  dataset TEXT,
  source_timestamp TEXT,
  dataset_version TEXT NOT NULL,
  fuzzy_candidates INTEGER NOT NULL DEFAULT 0,
  known_at TEXT NOT NULL,
  generation INTEGER NOT NULL
);

CREATE TABLE rosetta_negative_cache (
  namespace TEXT NOT NULL,
  symbol TEXT NOT NULL,
  checked_at TEXT NOT NULL,
  reason TEXT NOT NULL,
  PRIMARY KEY (namespace, symbol)
);
