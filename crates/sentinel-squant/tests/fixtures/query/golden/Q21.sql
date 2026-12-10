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
f3 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 0 AND a.date = p.t JOIN sq_calendar s ON s.cal = 0 AND s.idx <= a.idx AND s.idx > a.idx - $3::BIGINT
),
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $4::BIGINT AND $5::BIGINT
),
ds_ca AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ratio_numerator AS rn, e.ratio_denominator AS rd, e.cash_amount, e.currency, CAST(date_diff('day', DATE '1970-01-01', e.ex_date) AS BIGINT) * 86400000000000 AS ex_ns
  FROM read_parquet('/sentinel/data/parquet/corporate_actions/**/*.parquet', hive_partitioning = true, union_by_name = true) e
  WHERE e.known_at <= $1::BIGINT AND e.year >= $6::BIGINT
),
sq_caf AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ex_ns, e.cash_amount, pb.pts, pb.pka,
    CASE WHEN e.kind IN ('split', 'bonus') THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd > 1 THEN e.rd / e.rn END WHEN e.kind = 'reverse_split' THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd < 1 THEN e.rd / e.rn END ELSE 1.0 END AS sf
  FROM ds_ca e
  LEFT JOIN LATERAL (SELECT b.timestamp_ns AS pts, min(b.known_at_ns) AS pka FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns < e.ex_ns GROUP BY b.timestamp_ns ORDER BY b.timestamp_ns DESC LIMIT 1) pb ON TRUE
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f3 f
  LEFT JOIN LATERAL (SELECT c.close / (p.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > p.day AND e.ex_date <= f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z)) - 1 AS v, c.day AS dt, c.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE) s ON TRUE
),
n5 AS (
  SELECT f.pk AS fk, CASE WHEN count(n4.v) >= $7::BIGINT THEN stddev_samp(n4.v) END AS v FROM f3 f LEFT JOIN n4 ON n4.fk = f.fk GROUP BY f.pk
),
f6 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 0 AND a.date = p.t JOIN sq_calendar s ON s.cal = 0 AND s.idx <= a.idx AND s.idx > a.idx - $8::BIGINT
),
n7 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f6 f
  LEFT JOIN LATERAL (SELECT c.close / (p.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > p.day AND e.ex_date <= f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z)) - 1 AS v, c.day AS dt, c.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE) s ON TRUE
),
f8 AS (
  SELECT row_number() OVER (ORDER BY p.fk) AS fk, p.fk AS pk, p.d, $9::VARCHAR AS figi, p.ps, p.t, p.tts, p.cut, 0 AS k
  FROM f6 p
),
n9 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f8 f
  LEFT JOIN LATERAL (SELECT c.close / (p.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > p.day AND e.ex_date <= f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z)) - 1 AS v, c.day AS dt, c.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE) s ON TRUE
),
n10 AS (
  SELECT f.pk AS fk, n9.v AS v FROM f8 f LEFT JOIN n9 ON n9.fk = f.fk
),
n11 AS (
  SELECT f.pk AS fk, CASE WHEN count(CASE WHEN n7.v IS NOT NULL AND n10.v IS NOT NULL THEN 1 END) >= $7::BIGINT THEN corr(n7.v, n10.v) END AS v FROM f6 f LEFT JOIN n7 ON n7.fk = f.fk LEFT JOIN n10 ON n10.fk = f.fk GROUP BY f.pk
),
f12 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut, 0 AS k
  FROM f2 p JOIN sq_calendar s ON s.cal = 0 AND s.date <= p.t AND s.date > CAST(p.t - to_years($10::BIGINT) AS DATE)
),
n13 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f12 f
  LEFT JOIN LATERAL (SELECT c.close / (p.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > p.day AND e.ex_date <= f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z)) - 1 AS v, c.day AS dt, c.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE) s ON TRUE
),
n14 AS (
  SELECT f.pk AS fk, CASE WHEN count(n13.v) >= $11::BIGINT THEN skewness(n13.v) END AS v FROM f12 f LEFT JOIN n13 ON n13.fk = f.fk GROUP BY f.pk
),
n15 AS (
  SELECT f.pk AS fk, CASE WHEN count(n13.v) >= $10::BIGINT THEN quantile_cont(n13.v, $12::DOUBLE) END AS v FROM f12 f LEFT JOIN n13 ON n13.fk = f.fk GROUP BY f.pk
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n5.v AS c2, n11.v AS c3, n14.v AS c4, n15.v AS c5, CAST(NULL AS VARCHAR) AS c6, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n5 ON n5.fk = f.fk LEFT JOIN n11 ON n11.fk = f.fk LEFT JOIN n14 ON n14.fk = f.fk LEFT JOIN n15 ON n15.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5, r.c6
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
