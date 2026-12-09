WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
u1 AS (
  SELECT r.d, r.cut, x.figi FROM sq_rd r CROSS JOIN (SELECT unnest([$2::VARCHAR]) AS figi) x
),
f2 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u1 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut
),
ds_em AS (
  SELECT x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/entity_map/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT y.name AS v, CAST(NULL AS DATE) AS dt, y.known_at AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > f.t) ORDER BY y.valid_from DESC LIMIT 1) s ON TRUE
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT y.currency AS v, CAST(NULL AS DATE) AS dt, y.known_at AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT m.currency, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > f.t) ORDER BY y.valid_from DESC LIMIT 1) s ON TRUE
),
sq_fx AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.close, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.asset_class = 'CUR' AND x.year <= $4::BIGINT
),
n5 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT x.r AS v, x.dt, x.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.close AS r, b.day AS dt, greatest(b.known_at_ns, m.known_at) AS ka FROM (SELECT y.figi, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1 AND y.name = $3::VARCHAR) m JOIN sq_fx b ON b.figi = m.figi WHERE b.day <= f.t AND b.known_at_ns <= f.cut AND m.valid_from <= b.day AND (m.valid_to IS NULL OR m.valid_to > b.day) ORDER BY b.day DESC, b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) x) s ON TRUE
),
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $5::BIGINT AND $4::BIGINT AND x.figi IN ($2::VARCHAR)
),
n6 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT b.close AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, (SELECT y.currency FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > f.t) ORDER BY y.valid_from DESC LIMIT 1) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
n7 AS (
  SELECT f.fk, CASE WHEN l.v IS NULL THEN NULL WHEN l.cu = $6::VARCHAR THEN l.v ELSE l.v * coalesce(d.r, 1.0 / i.r) END AS v, l.dt, l.ka, l.pe, l.vi, $6::VARCHAR AS cu, l.fy, l.fp, l.q
  FROM f2 f LEFT JOIN n6 l ON l.fk = f.fk
  LEFT JOIN LATERAL (SELECT b.close AS r, b.day AS dt, greatest(b.known_at_ns, m.known_at) AS ka FROM (SELECT y.figi, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1 AND y.name = l.cu || $6::VARCHAR) m JOIN sq_fx b ON b.figi = m.figi WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut AND m.valid_from <= b.day AND (m.valid_to IS NULL OR m.valid_to > b.day) ORDER BY b.day DESC, b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) d ON TRUE
  LEFT JOIN LATERAL (SELECT b.close AS r, b.day AS dt, greatest(b.known_at_ns, m.known_at) AS ka FROM (SELECT y.figi, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1 AND y.name = $6::VARCHAR || l.cu) m JOIN sq_fx b ON b.figi = m.figi WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut AND m.valid_from <= b.day AND (m.valid_to IS NULL OR m.valid_to > b.day) ORDER BY b.day DESC, b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) i ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n3.v AS c2, n4.v AS c3, n5.v AS c4, n7.v AS c5, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n3.q, []), coalesce(n4.q, []), coalesce(n5.q, []), coalesce(n7.q, [])]))), ','), '') AS c6, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n4 ON n4.fk = f.fk LEFT JOIN n5 ON n5.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5, r.c6
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
