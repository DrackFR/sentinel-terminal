WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
u1 AS (
  SELECT r.d, x.figi FROM sq_rd r CROSS JOIN (SELECT unnest([$2::VARCHAR]) AS figi) x
),
f2 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u1 u JOIN sq_rd r ON r.d = u.d
),
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $3::BIGINT AND $4::BIGINT AND x.figi IN ($2::VARCHAR)
  QUALIFY row_number() OVER (PARTITION BY x.figi, x.timestamp_ns ORDER BY x.known_at_ns) = 1
),
ds_ca AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ratio_numerator AS rn, e.ratio_denominator AS rd, e.cash_amount, e.currency, CAST(date_diff('day', DATE '1970-01-01', e.ex_date) AS BIGINT) * 86400000000000 AS ex_ns
  FROM read_parquet('/sentinel/data/parquet/corporate_actions/**/*.parquet', hive_partitioning = true, union_by_name = true) e
  WHERE e.known_at <= $1::BIGINT AND e.year >= $5::BIGINT AND e.figi IN ($2::VARCHAR)
),
sq_caf AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ex_ns, pb.known_at_ns AS prev_ka,
    CASE WHEN e.kind IN ('split', 'bonus') THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd > 1 THEN e.rd / e.rn END WHEN e.kind = 'reverse_split' THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd < 1 THEN e.rd / e.rn END ELSE 1.0 END AS sf,
    CASE WHEN e.kind IN ('split', 'bonus') THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd > 1 THEN e.rd / e.rn END WHEN e.kind = 'reverse_split' THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd < 1 THEN e.rd / e.rn END WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN pb.close IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pb.close > 0 AND e.cash_amount < pb.close THEN 1.0 - e.cash_amount / pb.close END ELSE 1.0 END AS tf
  FROM ds_ca e
  LEFT JOIN LATERAL (SELECT b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns < e.ex_ns ORDER BY b.timestamp_ns DESC LIMIT 1) pb ON TRUE
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(e.tf IS NULL) THEN NULL ELSE product(e.tf) END FROM sq_caf e WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.prev_ka IS NULL OR e.prev_ka <= f.cut)) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC LIMIT 1) s ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n3.v AS c2, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n3.q, [])]))), ','), '') AS c3, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
