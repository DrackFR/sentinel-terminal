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
  SELECT row_number() OVER (ORDER BY u.d, u.figi, s.ps) AS fk, 0 AS pk, u.d, u.figi, s.ps AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u1 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut CROSS JOIN range(0, $3::BIGINT) AS s(ps)
),
ds_em AS (
  SELECT x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/entity_map/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.open_data_id AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
ds_fund AS (
  SELECT x.open_data_id, x.figi, x.metric, x.period_end, x.fiscal_period, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.value, x.currency, x.vintage_id, x.known_at
  FROM read_parquet('/sentinel/data/parquet/fundamentals_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.metric IN ($4::VARCHAR)
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT CASE WHEN count(*) = 4 THEN sum(z.value) END AS v, max(z.period_end) AS dt, max(z.known_at) AS ka, make_date(CAST(($7::BIGINT + f.ps) AS BIGINT), $5::BIGINT, $6::BIGINT) AS pe, arg_max(z.vintage_id, z.period_end) AS vi, arg_max(z.currency, z.period_end) AS cu, CAST(($7::BIGINT + f.ps) AS BIGINT) AS fy, 'FY' AS fp, CASE WHEN count(*) < 4 THEN ['calendarize_insufficient'] END AS q FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $4::VARCHAR AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period IN ('Q1', 'Q2', 'Q3', 'Q4')) y WHERE y.rn = 1 AND y.fka <= f.tts) z WHERE z.period_end > make_date(CAST(($7::BIGINT + f.ps) - 1 AS BIGINT), $5::BIGINT, $6::BIGINT) AND z.period_end <= make_date(CAST(($7::BIGINT + f.ps) AS BIGINT), $5::BIGINT, $6::BIGINT)) s ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n4.fy AS c2, n4.fp AS c3, n4.pe AS c4, n4.v AS c5, make_timestamp_ns(n4.ka) AS c6, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n4.q, []), coalesce(n4.q, [])]))), ','), '') AS c7, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n4 ON n4.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5, r.c6, r.c7
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
