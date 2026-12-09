WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
u1 AS (
  SELECT r.d, r.cut, x.figi FROM sq_rd r CROSS JOIN (SELECT unnest([$2::VARCHAR, $3::VARCHAR]) AS figi) x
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
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.open_data_id AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
ds_fund AS (
  SELECT x.open_data_id, x.figi, x.metric, x.period_end, x.fiscal_period, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.value, x.currency, x.vintage_id, x.known_at
  FROM read_parquet('/sentinel/data/parquet/fundamentals_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.metric IN ($4::VARCHAR, $5::VARCHAR)
),
n4 AS (
  SELECT f.fk, s.v, s.n, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT sum(z.value) AS v, count(*) AS n, max(z.period_end) AS dt, max(z.known_at) AS ka, max(z.period_end) AS pe, arg_max(z.vintage_id, z.period_end) AS vi, arg_max(z.currency, z.period_end) AS cu, arg_max(z.fiscal_year, z.period_end) AS fy, 'LTM' AS fp FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $5::VARCHAR AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period IN ('Q1', 'Q2', 'Q3', 'Q4')) y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk BETWEEN 1 - $6::BIGINT AND 4 - $6::BIGINT) s ON TRUE
),
n5 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $5::VARCHAR AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $6::BIGINT) s ON TRUE
),
n6 AS (
  SELECT f.fk, CASE WHEN a.n = 4 THEN a.v ELSE b.v END AS v, CASE WHEN a.n = 4 THEN a.dt ELSE b.dt END AS dt, CASE WHEN a.n = 4 THEN a.ka ELSE b.ka END AS ka, CASE WHEN a.n = 4 THEN a.pe ELSE b.pe END AS pe, CASE WHEN a.n = 4 THEN a.vi ELSE b.vi END AS vi, CASE WHEN a.n = 4 THEN a.cu ELSE b.cu END AS cu, CASE WHEN a.n = 4 THEN a.fy ELSE b.fy END AS fy, 'LTM' AS fp, CASE WHEN a.n = 4 THEN NULL WHEN b.v IS NOT NULL THEN ['ltm_fy_fallback'] END AS q
  FROM f2 f LEFT JOIN n4 a ON a.fk = f.fk LEFT JOIN n5 b ON b.fk = f.fk
),
n7 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $5::VARCHAR AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $7::BIGINT) s ON TRUE
),
n8 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $4::VARCHAR AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period IN ('Q1', 'Q2', 'Q3', 'Q4')) y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $6::BIGINT) s ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n6.v AS c2, n7.v AS c3, n8.v AS c4, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n6.q, []), coalesce(n7.q, []), coalesce(n8.q, [])]))), ','), '') AS c5, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n6 ON n6.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk LEFT JOIN n8 ON n8.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
