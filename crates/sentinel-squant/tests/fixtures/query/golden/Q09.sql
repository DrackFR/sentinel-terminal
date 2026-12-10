WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
ds_idx AS (
  SELECT x.index_id, x.figi, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/index_membership_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.index_id = $2::VARCHAR
),
u1 AS (
  SELECT g.d, g.cut, g.figi FROM (SELECT y.* FROM (SELECT r.d, r.cut, x.figi, x.valid_from, x.valid_to, row_number() OVER (PARTITION BY r.d, r.cut, x.figi, x.valid_from ORDER BY x.known_at DESC) AS rn
    FROM sq_rd r JOIN ds_idx x ON x.index_id = $2::VARCHAR AND x.known_at <= r.cut AND x.valid_from <= r.d) y
    WHERE y.rn = 1
    QUALIFY row_number() OVER (PARTITION BY y.d, y.cut, y.figi ORDER BY y.valid_from DESC) = 1) g
  WHERE g.valid_to IS NULL OR g.valid_to > g.d
),
u2 AS (
  SELECT r.d, r.cut, w.figi FROM sq_rd r JOIN sq_watchlist w ON w.name = $3::VARCHAR
  GROUP BY r.d, r.cut, w.figi
),
u3 AS (
  SELECT d, cut, figi FROM u1
  UNION
  SELECT d, cut, figi FROM u2
),
u4 AS (
  SELECT r.d, r.cut, x.figi FROM sq_rd r CROSS JOIN (SELECT unnest([$4::VARCHAR]) AS figi) x
),
u5 AS (
  SELECT d, cut, figi FROM u3
  EXCEPT
  SELECT d, cut, figi FROM u4
),
f6 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u5 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut
),
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $5::BIGINT AND $6::BIGINT
),
n7 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f6 f
  LEFT JOIN LATERAL (SELECT b.close AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n7.v AS c2, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n7.q, [])]))), ','), '') AS c3, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f6 f LEFT JOIN n7 ON n7.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
