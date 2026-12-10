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
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $3::BIGINT AND $4::BIGINT
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT b.close AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
ds_em AS (
  SELECT x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/entity_map/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.open_data_id AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
ds_fund AS (
  SELECT x.open_data_id, x.figi, x.metric, x.period_end, x.fiscal_period, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.value, x.currency, x.vintage_id, x.known_at
  FROM read_parquet('/sentinel/data/parquet/fundamentals_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.metric IN ($5::VARCHAR, $6::VARCHAR)
),
n5 AS (
  SELECT f.fk, s.v, s.n, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp
  FROM f2 f LEFT JOIN n4 ON n4.fk = f.fk
  LEFT JOIN LATERAL (SELECT sum(z.value) AS v, count(*) AS n, max(z.period_end) AS dt, max(z.known_at) AS ka, max(z.period_end) AS pe, arg_max(z.vintage_id, z.period_end) AS vi, arg_max(z.currency, z.period_end) AS cu, arg_max(z.fiscal_year, z.period_end) AS fy, 'LTM' AS fp FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $5::VARCHAR AND (x.open_data_id = n4.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period IN ('Q1', 'Q2', 'Q3', 'Q4')) y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk BETWEEN 1 - $7::BIGINT AND 4 - $7::BIGINT) s ON TRUE
),
n6 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n4 ON n4.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $5::VARCHAR AND (x.open_data_id = n4.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $7::BIGINT) s ON TRUE
),
n7 AS (
  SELECT f.fk, CASE WHEN a.n = 4 THEN a.v ELSE b.v END AS v, CASE WHEN a.n = 4 THEN a.dt ELSE b.dt END AS dt, CASE WHEN a.n = 4 THEN a.ka ELSE b.ka END AS ka, CASE WHEN a.n = 4 THEN a.pe ELSE b.pe END AS pe, CASE WHEN a.n = 4 THEN a.vi ELSE b.vi END AS vi, CASE WHEN a.n = 4 THEN a.cu ELSE b.cu END AS cu, CASE WHEN a.n = 4 THEN a.fy ELSE b.fy END AS fy, 'LTM' AS fp, CASE WHEN a.n = 4 THEN NULL WHEN b.v IS NOT NULL THEN ['ltm_fy_fallback'] END AS q
  FROM f2 f LEFT JOIN n5 a ON a.fk = f.fk LEFT JOIN n6 b ON b.fk = f.fk
),
n8 AS (
  SELECT a.fk, CASE WHEN a.x0 IS NULL THEN NULL ELSE rank() OVER (PARTITION BY a.d, a.t, a.ps, a.cut ORDER BY a.x0) + (count(*) OVER (PARTITION BY a.d, a.t, a.ps, a.cut, a.x0) - 1) / 2.0 END AS v
  FROM (SELECT f.fk, f.d, f.t, f.ps, f.cut, f.figi, (n3.v / n7.v) AS x0 FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk) a
),
n9 AS (
  SELECT a.fk, CASE WHEN a.x0 IS NULL THEN NULL ELSE (rank() OVER (PARTITION BY a.d, a.t, a.ps, a.cut ORDER BY a.x0) + (count(*) OVER (PARTITION BY a.d, a.t, a.ps, a.cut, a.x0) - 1) / 2.0) / count(a.x0) OVER (PARTITION BY a.d, a.t, a.ps, a.cut) END AS v
  FROM (SELECT f.fk, f.d, f.t, f.ps, f.cut, f.figi, (n3.v / n7.v) AS x0 FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk) a
),
n10 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT c.close / p.close - 1 AS v, c.day AS dt, c.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE) s ON TRUE
),
n11 AS (
  SELECT a.fk, a.x0 - avg(a.x0) OVER (PARTITION BY a.d, a.t, a.ps, a.cut) AS v
  FROM (SELECT f.fk, f.d, f.t, f.ps, f.cut, f.figi, n10.v AS x0 FROM f2 f LEFT JOIN n10 ON n10.fk = f.fk) a
),
n12 AS (
  SELECT a.fk, least(greatest(a.x0, quantile_cont(a.x0, $8::DOUBLE) OVER (PARTITION BY a.d, a.t, a.ps, a.cut)), quantile_cont(a.x0, $9::DOUBLE) OVER (PARTITION BY a.d, a.t, a.ps, a.cut)) AS v
  FROM (SELECT f.fk, f.d, f.t, f.ps, f.cut, f.figi, (n3.v / n7.v) AS x0 FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk) a
),
n13 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n4 ON n4.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $6::VARCHAR AND (x.open_data_id = n4.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period IN ('Q1', 'Q2', 'Q3', 'Q4')) y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $7::BIGINT) s ON TRUE
),
n14 AS (
  SELECT a.fk, CASE WHEN a.x0 IS NULL THEN NULL ELSE 1 + CASE WHEN a.x0 > quantile_cont(a.x0, $10::DOUBLE) OVER (PARTITION BY a.d, a.t, a.ps, a.cut) THEN 1 ELSE 0 END + CASE WHEN a.x0 > quantile_cont(a.x0, $11::DOUBLE) OVER (PARTITION BY a.d, a.t, a.ps, a.cut) THEN 1 ELSE 0 END + CASE WHEN a.x0 > quantile_cont(a.x0, $12::DOUBLE) OVER (PARTITION BY a.d, a.t, a.ps, a.cut) THEN 1 ELSE 0 END + CASE WHEN a.x0 > quantile_cont(a.x0, $13::DOUBLE) OVER (PARTITION BY a.d, a.t, a.ps, a.cut) THEN 1 ELSE 0 END END AS v
  FROM (SELECT f.fk, f.d, f.t, f.ps, f.cut, f.figi, (n3.v * n13.v) AS x0 FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n13 ON n13.fk = f.fk) a
),
n15 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.sector AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.sector, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
n16 AS (
  SELECT a.fk, a.x0 - avg(a.x0) OVER (PARTITION BY a.d, a.t, a.ps, a.cut, a.b0) AS v
  FROM (SELECT f.fk, f.d, f.t, f.ps, f.cut, f.figi, n10.v AS x0, n15.v AS b0 FROM f2 f LEFT JOIN n10 ON n10.fk = f.fk LEFT JOIN n15 ON n15.fk = f.fk) a
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n8.v AS c2, n9.v AS c3, n11.v AS c4, n12.v AS c5, n14.v AS c6, n16.v AS c7, CAST(NULL AS VARCHAR) AS c8, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n8 ON n8.fk = f.fk LEFT JOIN n9 ON n9.fk = f.fk LEFT JOIN n11 ON n11.fk = f.fk LEFT JOIN n12 ON n12.fk = f.fk LEFT JOIN n14 ON n14.fk = f.fk LEFT JOIN n16 ON n16.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5, r.c6, r.c7, r.c8
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
