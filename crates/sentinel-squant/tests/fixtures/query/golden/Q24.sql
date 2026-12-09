WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1, bool_or(c.cal = 2) AS m2
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1, 2)
  GROUP BY c.date, c.eval_ts_ns
),
ds_idx AS (
  SELECT x.index_id, x.figi, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/index_membership_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.index_id = $2::VARCHAR
),
u1 AS (
  SELECT y.d, y.figi FROM (SELECT r.d, x.figi, x.valid_to, row_number() OVER (PARTITION BY r.d, x.figi, x.valid_from ORDER BY x.known_at DESC) AS rn
    FROM sq_rd r JOIN ds_idx x ON x.index_id = $2::VARCHAR AND x.known_at <= r.cut AND x.valid_from <= r.d) y
  WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > y.d)
  GROUP BY y.d, y.figi
),
f2 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1, r.m2
  FROM u1 u JOIN sq_rd r ON r.d = u.d
),
f3 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, least(s.eval_ts_ns, p.cut) AS cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 2 AND a.date = p.t JOIN sq_calendar s ON s.cal = 2 AND s.idx <= a.idx AND s.idx >= a.idx - $3::BIGINT
),
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $4::BIGINT AND $5::BIGINT
  QUALIFY row_number() OVER (PARTITION BY x.figi, x.timestamp_ns ORDER BY x.known_at_ns) = 1
),
ds_em AS (
  SELECT x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/entity_map/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
ds_ca AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ratio_numerator AS rn, e.ratio_denominator AS rd, e.cash_amount, e.currency, CAST(date_diff('day', DATE '1970-01-01', e.ex_date) AS BIGINT) * 86400000000000 AS ex_ns
  FROM read_parquet('/sentinel/data/parquet/corporate_actions/**/*.parquet', hive_partitioning = true, union_by_name = true) e
  WHERE e.known_at <= $1::BIGINT AND e.year >= $6::BIGINT
),
sq_caf AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ex_ns, pb.known_at_ns AS prev_ka,
    CASE WHEN e.kind IN ('split', 'bonus') THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd > 1 THEN e.rd / e.rn END WHEN e.kind = 'reverse_split' THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd < 1 THEN e.rd / e.rn END ELSE 1.0 END AS sf,
    CASE WHEN e.kind IN ('split', 'bonus') THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd > 1 THEN e.rd / e.rn END WHEN e.kind = 'reverse_split' THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd < 1 THEN e.rd / e.rn END WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN pb.close IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pb.close > 0 AND e.cash_amount < pb.close THEN 1.0 - e.cash_amount / pb.close END ELSE 1.0 END AS tf
  FROM ds_ca e
  LEFT JOIN LATERAL (SELECT b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns < e.ex_ns ORDER BY b.timestamp_ns DESC LIMIT 1) pb ON TRUE
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f3 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(e.sf IS NULL) THEN NULL ELSE product(e.sf) END FROM sq_caf e WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.prev_ka IS NULL OR e.prev_ka <= f.cut) AND e.kind NOT IN ('dividend', 'jcp')) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, (SELECT y.currency FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > f.t) ORDER BY y.valid_from DESC LIMIT 1) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC LIMIT 1) s ON TRUE
),
n5 AS (
  SELECT f.pk AS fk, arg_min(n4.v, f.k) FILTER (WHERE n4.v IS NOT NULL) AS v, arg_min(n4.dt, f.k) FILTER (WHERE n4.v IS NOT NULL) AS dt, arg_min(n4.ka, f.k) FILTER (WHERE n4.v IS NOT NULL) AS ka, arg_min(n4.pe, f.k) FILTER (WHERE n4.v IS NOT NULL) AS pe, arg_min(n4.vi, f.k) FILTER (WHERE n4.v IS NOT NULL) AS vi, arg_min(n4.cu, f.k) FILTER (WHERE n4.v IS NOT NULL) AS cu, arg_min(n4.fy, f.k) FILTER (WHERE n4.v IS NOT NULL) AS fy, arg_min(n4.fp, f.k) FILTER (WHERE n4.v IS NOT NULL) AS fp, list_concat(coalesce(arg_min(n4.q, f.k) FILTER (WHERE n4.v IS NOT NULL), []), CASE WHEN min(f.k) FILTER (WHERE n4.v IS NOT NULL) > 0 THEN ['filled'] ELSE [] END) AS q FROM f3 f LEFT JOIN n4 ON n4.fk = f.fk GROUP BY f.pk
),
n6 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(e.sf IS NULL) THEN NULL ELSE product(e.sf) END FROM sq_caf e WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.prev_ka IS NULL OR e.prev_ka <= f.cut) AND e.kind NOT IN ('dividend', 'jcp')) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, (SELECT y.currency FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > f.t) ORDER BY y.valid_from DESC LIMIT 1) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC LIMIT 1) s ON TRUE
),
n7 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT y.open_data_id AS v, CAST(NULL AS DATE) AS dt, y.known_at AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > f.t) ORDER BY y.valid_from DESC LIMIT 1) s ON TRUE
),
ds_fund AS (
  SELECT x.open_data_id, x.figi, x.metric, x.period_end, x.fiscal_period, CAST(x.fiscal_year AS BIGINT) AS fiscal_year, x.value, x.currency, x.vintage_id, x.known_at
  FROM read_parquet('/sentinel/data/parquet/fundamentals_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.metric IN ($7::VARCHAR)
),
n8 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n7 ON n7.fk = f.fk
  LEFT JOIN LATERAL (SELECT z.value AS v, z.period_end AS dt, z.known_at AS ka, z.period_end AS pe, z.vintage_id AS vi, z.currency AS cu, z.fiscal_year AS fy, z.fiscal_period AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT p.*, row_number() OVER (ORDER BY p.period_end DESC, p.fiscal_year DESC, p.fiscal_period DESC) AS rk FROM (SELECT y.* FROM (SELECT x.value, x.period_end, x.known_at, x.vintage_id, x.currency, x.fiscal_year, x.fiscal_period, row_number() OVER (PARTITION BY x.fiscal_year, x.fiscal_period ORDER BY x.known_at DESC, x.vintage_id DESC) AS rn, min(x.known_at) OVER (PARTITION BY x.fiscal_year, x.fiscal_period) AS fka FROM ds_fund x WHERE x.metric = $7::VARCHAR AND (x.open_data_id = n7.v OR (x.open_data_id IS NULL AND x.figi = f.figi)) AND x.known_at <= f.cut AND x.fiscal_period = 'FY') y WHERE y.rn = 1 AND y.fka <= f.tts) p) z WHERE z.rk = 1 - $8::BIGINT) s ON TRUE
),
f9 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 0 AND a.date = p.t JOIN sq_calendar s ON s.cal = 0 AND s.idx <= a.idx AND s.idx > a.idx - $9::BIGINT
),
n10 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f9 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(e.sf IS NULL) THEN NULL ELSE product(e.sf) END FROM sq_caf e WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.prev_ka IS NULL OR e.prev_ka <= f.cut) AND e.kind NOT IN ('dividend', 'jcp')) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, (SELECT y.currency FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 AND (y.valid_to IS NULL OR y.valid_to > f.t) ORDER BY y.valid_from DESC LIMIT 1) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC LIMIT 1) s ON TRUE
),
n11 AS (
  SELECT f.pk AS fk, arg_max(n10.v, f.t) FILTER (WHERE n10.v IS NOT NULL) AS v FROM f9 f LEFT JOIN n10 ON n10.fk = f.fk GROUP BY f.pk
),
n12 AS (
  SELECT f.pk AS fk, arg_min(n10.v, f.t) FILTER (WHERE n10.v IS NOT NULL) AS v FROM f9 f LEFT JOIN n10 ON n10.fk = f.fk GROUP BY f.pk
),
res AS (
  SELECT make_timestamp_ns(f.tts) AS c0, f.figi AS c1, CASE WHEN f.m2 THEN n5.v END AS c2, CASE WHEN f.m2 THEN n5.dt END AS c3, CASE WHEN f.m2 THEN make_timestamp_ns(n5.ka) END AS c4, CASE WHEN f.m2 THEN n5.cu END AS c5, CASE WHEN f.m1 THEN make_timestamp_ns(n6.ka) END AS c6, CASE WHEN f.m1 THEN n8.vi END AS c7, CASE WHEN f.m1 THEN year(f.d) END AS c8, CASE WHEN f.m1 THEN ((n11.v / n12.v) - $10::BIGINT) END AS c9, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n5.q, []), coalesce(n5.q, []), coalesce(n5.q, []), coalesce(n5.q, []), coalesce(n6.q, []), coalesce(n8.q, [])]))), ','), '') AS c10, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n5 ON n5.fk = f.fk LEFT JOIN n6 ON n6.fk = f.fk LEFT JOIN n8 ON n8.fk = f.fk LEFT JOIN n11 ON n11.fk = f.fk LEFT JOIN n12 ON n12.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5, r.c6, r.c7, r.c8, r.c9, r.c10
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
