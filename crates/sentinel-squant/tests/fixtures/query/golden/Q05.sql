WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, $1::BIGINT AS cut, bool_or(c.cal = 1) AS m1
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
ds_macro AS (
  SELECT x.series_id, x.observation_date, x.known_at, x.realtime_end, x.vintage_id, x.value, x.is_preliminary
  FROM read_parquet('/sentinel/data/parquet/macro_pit_vintages/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT m.value AS v, m.observation_date AS dt, m.known_at AS ka, CAST(NULL AS DATE) AS pe, m.vintage_id AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_macro m WHERE m.series_id = $3::VARCHAR AND m.known_at <= f.cut AND (m.realtime_end IS NULL OR m.realtime_end > f.cut) AND NOT m.is_preliminary AND m.observation_date <= f.t ORDER BY m.observation_date DESC, m.known_at DESC, m.vintage_id DESC LIMIT 1) s ON TRUE
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT m.value AS v, m.observation_date AS dt, m.known_at AS ka, CAST(NULL AS DATE) AS pe, m.vintage_id AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_macro m WHERE m.series_id = $3::VARCHAR AND m.known_at <= f.cut AND (m.realtime_end IS NULL OR m.realtime_end > f.cut) AND m.observation_date <= f.t ORDER BY m.observation_date DESC, m.known_at DESC, m.vintage_id DESC LIMIT 1) s ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n3.v AS c2, n4.v AS c3, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n3.q, []), coalesce(n4.q, [])]))), ','), '') AS c4, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n4 ON n4.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
