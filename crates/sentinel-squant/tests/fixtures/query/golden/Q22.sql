WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
ds_em AS (
  SELECT x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/entity_map/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
sq_emd AS (
  SELECT g.d, g.cut, g.figi, g.open_data_id, g.lei, g.mic, g.asset_class, g.country, g.currency, g.sector, g.name
  FROM (SELECT y.* FROM (SELECT r.d, r.cut, m.figi, m.open_data_id, m.lei, m.mic, m.asset_class, m.country, m.currency, m.sector, m.name, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY r.d, r.cut, m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn
        FROM sq_rd r JOIN ds_em m ON m.known_at <= r.cut AND m.valid_from <= r.d) y
    WHERE y.rn = 1
    QUALIFY row_number() OVER (PARTITION BY y.d, y.cut, y.figi ORDER BY y.valid_from DESC) = 1) g
  WHERE g.valid_to IS NULL OR g.valid_to > g.d
),
u1 AS (
  SELECT e.d, e.cut, e.figi FROM sq_emd e WHERE e.asset_class IN ($2::VARCHAR) AND e.country IN ($3::VARCHAR, $4::VARCHAR)
),
f2 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.cut, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k
  FROM u1 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut
),
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $5::BIGINT AND $6::BIGINT
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT b.close AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, (SELECT g.currency FROM (SELECT y.currency, y.valid_to FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
sq_fx AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.close, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.asset_class = 'CUR' AND x.year <= $6::BIGINT
),
n4 AS (
  SELECT f.fk, CASE WHEN l.v IS NULL THEN NULL WHEN l.cu = $7::VARCHAR THEN l.v ELSE l.v * coalesce(d.r, 1.0 / i.r) END AS v, l.dt, l.ka, l.pe, l.vi, $7::VARCHAR AS cu, l.fy, l.fp, l.q
  FROM f2 f LEFT JOIN n3 l ON l.fk = f.fk
  LEFT JOIN LATERAL (SELECT g.r, g.dt, g.ka FROM (SELECT b.close AS r, b.day AS dt, b.timestamp_ns AS bts, b.known_at_ns AS bka, greatest(b.known_at_ns, m.known_at) AS ka, m.name AS nm, m.valid_to AS vt FROM sq_fx b JOIN (SELECT y.figi, y.name, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1) m ON m.figi = b.figi AND m.valid_from <= b.day WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut QUALIFY row_number() OVER (PARTITION BY b.figi, b.timestamp_ns, b.known_at_ns ORDER BY m.valid_from DESC) = 1) g WHERE g.nm = l.cu || $7::VARCHAR AND (g.vt IS NULL OR g.vt > g.dt) ORDER BY g.dt DESC, g.bts DESC, g.bka DESC LIMIT 1) d ON TRUE
  LEFT JOIN LATERAL (SELECT g.r, g.dt, g.ka FROM (SELECT b.close AS r, b.day AS dt, b.timestamp_ns AS bts, b.known_at_ns AS bka, greatest(b.known_at_ns, m.known_at) AS ka, m.name AS nm, m.valid_to AS vt FROM sq_fx b JOIN (SELECT y.figi, y.name, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1) m ON m.figi = b.figi AND m.valid_from <= b.day WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut QUALIFY row_number() OVER (PARTITION BY b.figi, b.timestamp_ns, b.known_at_ns ORDER BY m.valid_from DESC) = 1) g WHERE g.nm = $7::VARCHAR || l.cu AND (g.vt IS NULL OR g.vt > g.dt) ORDER BY g.dt DESC, g.bts DESC, g.bka DESC LIMIT 1) i ON TRUE
),
n5 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.open_data_id AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
ds_fund AS (
  SELECT x.open_data_id, x.figi, x.metric, x.period_end, x.fiscal_period, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.value, x.currency, x.vintage_id, x.known_at
  FROM read_parquet('/sentinel/data/parquet/fundamentals_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.metric IN ($8::VARCHAR)
),
n6 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n5 ON n5.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $8::VARCHAR AND (x.open_data_id = n5.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period IN ('Q1', 'Q2', 'Q3', 'Q4')) y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $9::BIGINT) s ON TRUE
),
n7 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.currency AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.currency, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
n8 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.name AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
u9 AS (
  SELECT b.* FROM f2 f LEFT JOIN n4 ON n4.fk = f.fk LEFT JOIN n6 ON n6.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk LEFT JOIN n8 ON n8.fk = f.fk
  JOIN u1 b ON b.d = f.d AND b.cut = f.cut AND b.figi = f.figi
  WHERE coalesce(((((n4.v * n6.v) BETWEEN $10::DOUBLE AND $11::DOUBLE) AND (n7.v IN ($12::VARCHAR, $7::VARCHAR))) AND contains(lower(n8.v), $13::VARCHAR)), false)
),
f10 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u9 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut
),
n11 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f10 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.name AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
n12 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f10 f
  LEFT JOIN LATERAL (SELECT b.close AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, (SELECT g.currency FROM (SELECT y.currency, y.valid_to FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
n13 AS (
  SELECT f.fk, CASE WHEN l.v IS NULL THEN NULL WHEN l.cu = $7::VARCHAR THEN l.v ELSE l.v * coalesce(d.r, 1.0 / i.r) END AS v, l.dt, l.ka, l.pe, l.vi, $7::VARCHAR AS cu, l.fy, l.fp, l.q
  FROM f10 f LEFT JOIN n12 l ON l.fk = f.fk
  LEFT JOIN LATERAL (SELECT g.r, g.dt, g.ka FROM (SELECT b.close AS r, b.day AS dt, b.timestamp_ns AS bts, b.known_at_ns AS bka, greatest(b.known_at_ns, m.known_at) AS ka, m.name AS nm, m.valid_to AS vt FROM sq_fx b JOIN (SELECT y.figi, y.name, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1) m ON m.figi = b.figi AND m.valid_from <= b.day WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut QUALIFY row_number() OVER (PARTITION BY b.figi, b.timestamp_ns, b.known_at_ns ORDER BY m.valid_from DESC) = 1) g WHERE g.nm = l.cu || $7::VARCHAR AND (g.vt IS NULL OR g.vt > g.dt) ORDER BY g.dt DESC, g.bts DESC, g.bka DESC LIMIT 1) d ON TRUE
  LEFT JOIN LATERAL (SELECT g.r, g.dt, g.ka FROM (SELECT b.close AS r, b.day AS dt, b.timestamp_ns AS bts, b.known_at_ns AS bka, greatest(b.known_at_ns, m.known_at) AS ka, m.name AS nm, m.valid_to AS vt FROM sq_fx b JOIN (SELECT y.figi, y.name, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1) m ON m.figi = b.figi AND m.valid_from <= b.day WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut QUALIFY row_number() OVER (PARTITION BY b.figi, b.timestamp_ns, b.known_at_ns ORDER BY m.valid_from DESC) = 1) g WHERE g.nm = $7::VARCHAR || l.cu AND (g.vt IS NULL OR g.vt > g.dt) ORDER BY g.dt DESC, g.bts DESC, g.bka DESC LIMIT 1) i ON TRUE
),
n14 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f10 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.open_data_id AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
n15 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f10 f LEFT JOIN n14 ON n14.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $8::VARCHAR AND (x.open_data_id = n14.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period IN ('Q1', 'Q2', 'Q3', 'Q4')) y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $9::BIGINT) s ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n11.v AS c2, ((n13.v * n15.v) / $14::DOUBLE) AS c3, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n11.q, []), coalesce(n13.q, []), coalesce(n15.q, [])]))), ','), '') AS c4, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f10 f LEFT JOIN n11 ON n11.fk = f.fk LEFT JOIN n13 ON n13.fk = f.fk LEFT JOIN n15 ON n15.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4
FROM res r
WHERE r.c2 IS NOT NULL AND r.c3 IS NOT NULL
ORDER BY r.h_d, r.h_id, r.h_ps
