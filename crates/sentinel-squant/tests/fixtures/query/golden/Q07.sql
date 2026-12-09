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
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $3::BIGINT AND $4::BIGINT AND x.figi IN ($2::VARCHAR)
),
ds_ca AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ratio_numerator AS rn, e.ratio_denominator AS rd, e.cash_amount, e.currency, CAST(date_diff('day', DATE '1970-01-01', e.ex_date) AS BIGINT) * 86400000000000 AS ex_ns
  FROM read_parquet('/sentinel/data/parquet/corporate_actions/**/*.parquet', hive_partitioning = true, union_by_name = true) e
  WHERE e.known_at <= $1::BIGINT AND e.year >= $5::BIGINT AND e.figi IN ($2::VARCHAR)
),
sq_caf AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ex_ns, e.cash_amount, pb.pts, pb.pka,
    CASE WHEN e.kind IN ('split', 'bonus') THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd > 1 THEN e.rd / e.rn END WHEN e.kind = 'reverse_split' THEN CASE WHEN e.rn > 0 AND e.rd > 0 AND isfinite(e.rn) AND isfinite(e.rd) AND e.rn / e.rd < 1 THEN e.rd / e.rn END ELSE 1.0 END AS sf
  FROM ds_ca e
  LEFT JOIN LATERAL (SELECT b.timestamp_ns AS pts, min(b.known_at_ns) AS pka FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns < e.ex_ns GROUP BY b.timestamp_ns ORDER BY b.timestamp_ns DESC LIMIT 1) pb ON TRUE
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
f4 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut AS cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 1 AND a.date = p.t JOIN sq_calendar s ON s.cal = 1 AND s.idx = a.idx - $6::BIGINT
),
n5 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f4 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
n6 AS (
  SELECT f.pk AS fk, n5.v AS v FROM f4 f LEFT JOIN n5 ON n5.fk = f.fk
),
f7 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 0 AND a.date = p.t JOIN sq_calendar s ON s.cal = 0 AND s.idx <= a.idx AND s.idx > a.idx - $8::BIGINT
),
n8 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f7 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
n9 AS (
  SELECT f.pk AS fk, CASE WHEN count(n8.v) >= $9::BIGINT THEN avg(n8.v) END AS v FROM f7 f LEFT JOIN n8 ON n8.fk = f.fk GROUP BY f.pk
),
f10 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, p.cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 0 AND a.date = p.t JOIN sq_calendar s ON s.cal = 0 AND s.idx <= a.idx AND s.idx > a.idx - $10::BIGINT
),
n11 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f10 f
  LEFT JOIN LATERAL (SELECT c.close / (p.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > p.day AND e.ex_date <= f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z)) - 1 AS v, c.day AS dt, c.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE) s ON TRUE
),
n12 AS (
  SELECT f.pk AS fk, CASE WHEN count(n11.v) >= $11::BIGINT THEN stddev_samp(n11.v) END AS v FROM f10 f LEFT JOIN n11 ON n11.fk = f.fk GROUP BY f.pk
),
f13 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, least(s.eval_ts_ns, p.cut) AS cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 1 AND a.date = p.t JOIN sq_calendar s ON s.cal = 1 AND s.out AND s.idx <= a.idx
),
n14 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f13 f
  LEFT JOIN LATERAL (SELECT c.close / (p.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > p.day AND e.ex_date <= f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z)) - 1 AS v, c.day AS dt, c.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT b.timestamp_ns, b.day, b.close, b.known_at_ns FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) c JOIN LATERAL (SELECT b.day, b.close FROM ds_bars b WHERE b.figi = f.figi AND b.timestamp_ns < c.timestamp_ns AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) p ON TRUE) s ON TRUE
),
n15 AS (
  SELECT f.pk AS fk, product(1 + n14.v) - 1 AS v FROM f13 f LEFT JOIN n14 ON n14.fk = f.fk GROUP BY f.pk
),
f16 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, least(s.eval_ts_ns, p.cut) AS cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 1 AND a.date = p.t JOIN sq_calendar s ON s.cal = 1 AND s.idx = a.idx - $9::BIGINT
),
n17 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f16 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
n18 AS (
  SELECT f.pk AS fk, n17.v AS v FROM f16 f LEFT JOIN n17 ON n17.fk = f.fk
),
f19 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, least(s.eval_ts_ns, p.cut) AS cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 1 AND a.date = p.t JOIN sq_calendar s ON s.cal = 1 AND s.idx = a.idx - $12::BIGINT
),
n20 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f19 f
  LEFT JOIN LATERAL (SELECT b.close * (SELECT CASE WHEN count(*) = 0 THEN 1.0 WHEN bool_or(z.x IS NULL) THEN NULL ELSE product(z.x) END FROM (SELECT CASE WHEN e.kind IN ('dividend', 'jcp') THEN CASE WHEN e.pts IS NULL THEN 1.0 WHEN e.cash_amount > 0 AND isfinite(e.cash_amount) AND pc.close > 0 AND e.cash_amount < pc.close THEN 1.0 - e.cash_amount / pc.close END ELSE e.sf END AS x FROM sq_caf e LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = e.figi AND b.timestamp_ns = e.pts AND b.known_at_ns <= f.cut ORDER BY b.known_at_ns DESC LIMIT 1) pc ON TRUE WHERE e.figi = f.figi AND e.ex_date > f.t AND e.known_at <= f.cut AND e.ex_ns <= f.cut AND (e.kind NOT IN ('dividend', 'jcp') OR e.pts IS NULL OR e.pka <= f.cut)) z) AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
n21 AS (
  SELECT f.pk AS fk, n20.v AS v FROM f19 f LEFT JOIN n20 ON n20.fk = f.fk
),
n22 AS (
  SELECT f.pk AS fk, sum(n14.v * pow($13::DOUBLE, f.k)) / sum(CASE WHEN n14.v IS NOT NULL THEN pow($13::DOUBLE, f.k) END) AS v FROM f13 f LEFT JOIN n14 ON n14.fk = f.fk GROUP BY f.pk
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, ((n3.v / n6.v) - $7::DOUBLE) AS c2, n9.v AS c3, n12.v AS c4, n15.v AS c5, n18.v AS c6, (n3.v - n21.v) AS c7, n22.v AS c8, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n3.q, []), coalesce(n3.q, [])]))), ','), '') AS c9, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n6 ON n6.fk = f.fk LEFT JOIN n9 ON n9.fk = f.fk LEFT JOIN n12 ON n12.fk = f.fk LEFT JOIN n15 ON n15.fk = f.fk LEFT JOIN n18 ON n18.fk = f.fk LEFT JOIN n21 ON n21.fk = f.fk LEFT JOIN n22 ON n22.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5, r.c6, r.c7, r.c8, r.c9
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
