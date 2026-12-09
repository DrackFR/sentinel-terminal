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
f2 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u1 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut
),
ds_est AS (
  SELECT x.open_data_id, x.figi, x.metric, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.fiscal_period, x.period_end, x.source, x.mean, x.median, x.high, x.low, x.count, x.std, x.currency, x.vintage_id, x.known_at
  FROM read_parquet('/sentinel/data/parquet/estimates_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.metric IN ($3::VARCHAR)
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
ds_fact AS (
  SELECT x.open_data_id, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.fiscal_period, x.known_at
  FROM read_parquet('/sentinel/data/parquet/fundamentals_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT CAST(z.median AS DOUBLE) AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CASE WHEN z.odi IS NULL THEN ['fy1_period_end_rule'] END AS q FROM (SELECT w.*, row_number() OVER (ORDER BY w.period_end, w.fiscal_year, w.fiscal_period) AS rk FROM (SELECT y.* FROM (SELECT x.*, n3.v AS odi, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn FROM ds_est x WHERE x.metric = $3::VARCHAR AND x.source = 'consensus' AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1) w WHERE CASE WHEN w.odi IS NULL THEN w.period_end >= f.t ELSE NOT EXISTS (SELECT 1 FROM ds_fact a WHERE a.open_data_id = w.odi AND a.fiscal_year = w.fiscal_year AND a.fiscal_period = w.fiscal_period AND a.known_at <= f.cut) END) z WHERE z.rk = $4::BIGINT) s ON TRUE
),
n5 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT CAST(z.median AS DOUBLE) AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CASE WHEN z.odi IS NULL THEN ['fy1_period_end_rule'] END AS q FROM (SELECT w.*, row_number() OVER (ORDER BY w.period_end, w.fiscal_year, w.fiscal_period) AS rk FROM (SELECT y.* FROM (SELECT x.*, n3.v AS odi, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn FROM ds_est x WHERE x.metric = $3::VARCHAR AND x.source = 'consensus' AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1) w WHERE CASE WHEN w.odi IS NULL THEN w.period_end >= f.t ELSE NOT EXISTS (SELECT 1 FROM ds_fact a WHERE a.open_data_id = w.odi AND a.fiscal_year = w.fiscal_year AND a.fiscal_period = w.fiscal_period AND a.known_at <= f.cut) END) z WHERE z.rk = $5::BIGINT) s ON TRUE
),
n6 AS (
  SELECT f.fk, CASE WHEN a.v IS NULL OR b.v IS NULL THEN NULL ELSE greatest(0.0, least(1.0, date_diff('day', f.t, a.pe) / 365.0)) * a.v + (1 - greatest(0.0, least(1.0, date_diff('day', f.t, a.pe) / 365.0))) * b.v END AS v, f.t AS dt, greatest(a.ka, b.ka) AS ka, a.pe, a.vi, a.cu, a.fy, 'BF' AS fp, list_concat(coalesce(a.q, []), CASE WHEN a.v IS NULL OR b.v IS NULL THEN ['blend_incomplete'] ELSE [] END) AS q
  FROM f2 f LEFT JOIN n4 a ON a.fk = f.fk LEFT JOIN n5 b ON b.fk = f.fk
),
n7 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT CAST(z.mean AS DOUBLE) AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CASE WHEN z.odi IS NULL THEN ['fy1_period_end_rule'] END AS q FROM (SELECT w.*, row_number() OVER (ORDER BY w.period_end, w.fiscal_year, w.fiscal_period) AS rk FROM (SELECT y.* FROM (SELECT x.*, n3.v AS odi, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn FROM ds_est x WHERE x.metric = $3::VARCHAR AND x.source = 'consensus' AND (x.open_data_id = n3.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1) w WHERE CASE WHEN w.odi IS NULL THEN w.period_end >= f.t ELSE NOT EXISTS (SELECT 1 FROM ds_fact a WHERE a.open_data_id = w.odi AND a.fiscal_year = w.fiscal_year AND a.fiscal_period = w.fiscal_period AND a.known_at <= f.cut) END) z WHERE z.rk = $4::BIGINT) s ON TRUE
),
f8 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, least(s.eval_ts_ns, p.cut) AS cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 1 AND a.date = p.t JOIN sq_calendar s ON s.cal = 1 AND s.idx = a.idx - $6::BIGINT
),
n9 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f8 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.open_data_id AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
n10 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f8 f LEFT JOIN n9 ON n9.fk = f.fk
  LEFT JOIN LATERAL (SELECT CAST(z.mean AS DOUBLE) AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CASE WHEN z.odi IS NULL THEN ['fy1_period_end_rule'] END AS q FROM (SELECT w.*, row_number() OVER (ORDER BY w.period_end, w.fiscal_year, w.fiscal_period) AS rk FROM (SELECT y.* FROM (SELECT x.*, n9.v AS odi, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn FROM ds_est x WHERE x.metric = $3::VARCHAR AND x.source = 'consensus' AND (x.open_data_id = n9.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1) w WHERE CASE WHEN w.odi IS NULL THEN w.period_end >= f.t ELSE NOT EXISTS (SELECT 1 FROM ds_fact a WHERE a.open_data_id = w.odi AND a.fiscal_year = w.fiscal_year AND a.fiscal_period = w.fiscal_period AND a.known_at <= f.cut) END) z WHERE z.rk = $4::BIGINT) s ON TRUE
),
n11 AS (
  SELECT f.pk AS fk, n10.v AS v FROM f8 f LEFT JOIN n10 ON n10.fk = f.fk
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n6.v AS c2, ((n7.v / n11.v) - $7::DOUBLE) AS c3, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n6.q, []), coalesce(n7.q, [])]))), ','), '') AS c4, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n6 ON n6.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk LEFT JOIN n11 ON n11.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
