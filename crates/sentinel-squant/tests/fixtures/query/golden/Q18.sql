WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
ds_bars AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.open, x.high, x.low, x.close, x.volume, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.year BETWEEN $2::BIGINT AND $3::BIGINT
),
u1 AS (
  SELECT p.d, p.cut, p.figi, coalesce(p.weight, p.quantity * px.close / sum(p.quantity * px.close) OVER (PARTITION BY p.d, p.cut)) AS weight, p.quantity, CAST(NULL AS DOUBLE) AS market_value,
    list_concat(['unversioned_user_data'], list_concat(CASE WHEN coalesce(p.weight, p.quantity * px.close) IS NULL THEN ['weight_unavailable'] ELSE [] END, CASE WHEN bool_or(p.weight IS NULL AND px.close IS NULL) OVER (PARTITION BY p.d, p.cut) THEN ['weights_partial'] ELSE [] END)) AS q
  FROM (SELECT z.d, z.cut, z.figi, z.weight, z.quantity FROM (SELECT r.d, r.cut, x.figi, x.weight, x.quantity, dense_rank() OVER (PARTITION BY r.d, r.cut ORDER BY x.effective_date DESC) AS rk
          FROM sq_rd r JOIN sq_portfolio x ON x.portfolio = $4::VARCHAR AND x.weight IS NOT NULL AND x.effective_date <= r.d) z WHERE z.rk = 1
        UNION ALL
        SELECT r.d, r.cut, x.figi, CAST(NULL AS DOUBLE) AS weight, sum(x.quantity) AS quantity
          FROM sq_rd r JOIN sq_portfolio x ON x.portfolio = $4::VARCHAR AND x.weight IS NULL AND x.effective_date <= r.d
          GROUP BY r.d, r.cut, x.figi HAVING sum(x.quantity) <> 0) p
  LEFT JOIN LATERAL (SELECT b.close FROM ds_bars b WHERE b.figi = p.figi AND b.day <= p.d AND b.known_at_ns <= p.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) px ON TRUE
),
f2 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u1 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut
),
n3 AS (
  SELECT f.fk, u.quantity AS v, u.q AS q FROM f2 f LEFT JOIN u1 u ON u.d = f.t AND u.cut = f.cut AND u.figi = f.figi
),
f4 AS (
  SELECT row_number() OVER (ORDER BY p.fk, s.idx) AS fk, p.fk AS pk, p.d, p.figi, p.ps, s.date AS t, s.eval_ts_ns AS tts, least(s.eval_ts_ns, p.cut) AS cut, a.idx - s.idx AS k
  FROM f2 p JOIN sq_calendar a ON a.cal = 1 AND a.date = p.t JOIN sq_calendar s ON s.cal = 1 AND s.idx <= a.idx AND s.idx >= a.idx - $5::BIGINT
),
ds_em AS (
  SELECT x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/entity_map/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
n5 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f4 f
  LEFT JOIN LATERAL (SELECT b.close AS v, b.day AS dt, b.known_at_ns AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, (SELECT g.currency FROM (SELECT y.currency, y.valid_to FROM (SELECT m.currency, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_bars b WHERE b.figi = f.figi AND b.day = f.t AND b.known_at_ns <= f.cut ORDER BY b.timestamp_ns DESC, b.known_at_ns DESC LIMIT 1) s ON TRUE
),
sq_fx AS (
  SELECT x.figi, CAST(DATE '1970-01-01' + CAST(x.timestamp_ns // 86400000000000 AS INTEGER) AS DATE) AS day, x.timestamp_ns, x.close, x.known_at_ns
  FROM read_parquet('/sentinel/data/parquet/raw_ohlcv/**/*.parquet', hive_partitioning = true, union_by_name = true) x
  WHERE x.known_at_ns <= $1::BIGINT AND x.asset_class = 'CUR' AND x.year <= $3::BIGINT
),
n6 AS (
  SELECT f.fk, CASE WHEN l.v IS NULL THEN NULL WHEN l.cu = $6::VARCHAR THEN l.v ELSE l.v * coalesce(d.r, 1.0 / i.r) END AS v, l.dt, l.ka, l.pe, l.vi, $6::VARCHAR AS cu, l.fy, l.fp, l.q
  FROM f4 f LEFT JOIN n5 l ON l.fk = f.fk
  LEFT JOIN LATERAL (SELECT g.r, g.dt, g.ka FROM (SELECT b.close AS r, b.day AS dt, b.timestamp_ns AS bts, b.known_at_ns AS bka, greatest(b.known_at_ns, m.known_at) AS ka, m.name AS nm, m.valid_to AS vt FROM sq_fx b JOIN (SELECT y.figi, y.name, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1) m ON m.figi = b.figi AND m.valid_from <= b.day WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut QUALIFY row_number() OVER (PARTITION BY b.figi, b.timestamp_ns, b.known_at_ns ORDER BY m.valid_from DESC) = 1) g WHERE g.nm = l.cu || $6::VARCHAR AND (g.vt IS NULL OR g.vt > g.dt) ORDER BY g.dt DESC, g.bts DESC, g.bka DESC LIMIT 1) d ON TRUE
  LEFT JOIN LATERAL (SELECT g.r, g.dt, g.ka FROM (SELECT b.close AS r, b.day AS dt, b.timestamp_ns AS bts, b.known_at_ns AS bka, greatest(b.known_at_ns, m.known_at) AS ka, m.name AS nm, m.valid_to AS vt FROM sq_fx b JOIN (SELECT y.figi, y.name, y.known_at, y.valid_from, y.valid_to FROM (SELECT m.figi, m.name, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.asset_class = 'CUR' AND m.known_at <= f.cut) y WHERE y.rn = 1) m ON m.figi = b.figi AND m.valid_from <= b.day WHERE b.day <= coalesce(l.dt, f.t) AND b.known_at_ns <= f.cut QUALIFY row_number() OVER (PARTITION BY b.figi, b.timestamp_ns, b.known_at_ns ORDER BY m.valid_from DESC) = 1) g WHERE g.nm = $6::VARCHAR || l.cu AND (g.vt IS NULL OR g.vt > g.dt) ORDER BY g.dt DESC, g.bts DESC, g.bka DESC LIMIT 1) i ON TRUE
),
n7 AS (
  SELECT f.pk AS fk, arg_min(n6.v, f.k) FILTER (WHERE n6.v IS NOT NULL) AS v, arg_min(n6.dt, f.k) FILTER (WHERE n6.v IS NOT NULL) AS dt, arg_min(n6.ka, f.k) FILTER (WHERE n6.v IS NOT NULL) AS ka, arg_min(n6.pe, f.k) FILTER (WHERE n6.v IS NOT NULL) AS pe, arg_min(n6.vi, f.k) FILTER (WHERE n6.v IS NOT NULL) AS vi, arg_min(n6.cu, f.k) FILTER (WHERE n6.v IS NOT NULL) AS cu, arg_min(n6.fy, f.k) FILTER (WHERE n6.v IS NOT NULL) AS fy, arg_min(n6.fp, f.k) FILTER (WHERE n6.v IS NOT NULL) AS fp, list_concat(coalesce(arg_min(n6.q, f.k) FILTER (WHERE n6.v IS NOT NULL), []), CASE WHEN min(f.k) FILTER (WHERE n6.v IS NOT NULL) > 0 THEN ['filled'] ELSE [] END) AS q FROM f4 f LEFT JOIN n6 ON n6.fk = f.fk GROUP BY f.pk
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, (SELECT w.weight FROM u1 w WHERE w.d = f.d AND w.cut = f.cut AND w.figi = f.figi LIMIT 1) AS c2, n3.v AS c3, n7.v AS c4, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n3.q, []), coalesce(n7.q, [])]))), ','), '') AS c5, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n7 ON n7.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
