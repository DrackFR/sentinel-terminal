WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
ds_em AS (
  SELECT x.figi, x.open_data_id, x.lei, x.mic, x.asset_class, x.country, x.currency, x.sector, x.name, x.valid_from, x.valid_to, x.known_at
  FROM read_parquet('/sentinel/data/parquet/entity_map/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT
),
sq_emd AS (
  SELECT g.d, g.cut, g.figi, g.open_data_id, g.lei, g.mic, g.asset_class, g.country, g.currency, g.sector, g.name
  FROM (SELECT y.* FROM (SELECT r.d, r.cut, m.figi, m.open_data_id, m.lei, m.mic, m.asset_class, m.country, m.currency, m.sector, m.name, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY r.d, r.cut, m.figi, m.valid_from ORDER BY m.known_at DESC) AS rn
        FROM sq_rd r JOIN ds_em m ON m.known_at <= r.cut AND m.valid_from <= r.d) y
    WHERE y.rn = 1
    QUALIFY row_number() OVER (PARTITION BY y.d, y.cut, y.figi ORDER BY y.valid_from DESC) = 1) g
  WHERE g.valid_to IS NULL OR g.valid_to > g.d
),
u1 AS (
  SELECT r.d, r.cut, x.figi FROM sq_rd r CROSS JOIN (SELECT unnest([$2::VARCHAR]) AS figi) x
  UNION
  SELECT e.d, e.cut, e.figi FROM sq_emd e WHERE e.lei IN ($3::VARCHAR)
),
f2 AS (
  SELECT row_number() OVER (ORDER BY u.d, u.figi) AS fk, 0 AS pk, u.d, u.figi, 0 AS ps, u.d AS t, r.tts, r.cut, 0 AS k, r.m1
  FROM u1 u JOIN sq_rd r ON r.d = u.d AND r.cut = u.cut
),
ds_kpi AS (
  SELECT x.entity, x.metric, x.value, x.review_status, x.known_at
  FROM read_parquet('/sentinel/data/parquet/extracted_kpis/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.metric = $4::VARCHAR
),
n3 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.open_data_id AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.open_data_id, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
n4 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk
  LEFT JOIN LATERAL (SELECT k.value AS v, CAST(NULL AS DATE) AS dt, k.known_at AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_kpi k WHERE k.metric = $4::VARCHAR AND (k.entity = f.figi OR k.entity = n3.v) AND k.known_at <= f.cut ORDER BY k.known_at DESC LIMIT 1) s ON TRUE
),
ds_ca AS (
  SELECT e.figi, e.kind, e.ex_date, e.known_at, e.ratio_numerator AS rn, e.ratio_denominator AS rd, e.cash_amount, e.currency, CAST(date_diff('day', DATE '1970-01-01', e.ex_date) AS BIGINT) * 86400000000000 AS ex_ns
  FROM read_parquet('/sentinel/data/parquet/corporate_actions/**/*.parquet', hive_partitioning = true, union_by_name = true) e
  WHERE e.known_at <= $1::BIGINT AND e.year >= $5::BIGINT
),
n5 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT sum(e.cash_amount) AS v, min(e.ex_date) AS dt, max(e.known_at) AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, min(e.currency) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_ca e WHERE e.figi = f.figi AND e.ex_date = f.t AND e.kind IN ('dividend', 'jcp') AND e.known_at <= f.cut AND e.ex_ns <= f.cut) s ON TRUE
),
n6 AS (
  SELECT f.fk, s.v, s.dt, s.ka, s.pe, s.vi, s.cu, s.fy, s.fp, s.q
  FROM f2 f
  LEFT JOIN LATERAL (SELECT product(e.rn / e.rd) AS v, min(e.ex_date) AS dt, max(e.known_at) AS ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM ds_ca e WHERE e.figi = f.figi AND e.ex_date = f.t AND e.kind IN ('split', 'reverse_split', 'bonus') AND e.known_at <= f.cut AND e.ex_ns <= f.cut) s ON TRUE
),
res AS (
  SELECT f.d AS c0, f.figi AS c1, n4.v AS c2, n5.v AS c3, n6.v AS c4, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n4.q, []), coalesce(n5.q, []), coalesce(n6.q, [])]))), ','), '') AS c5, f.d AS h_d, f.figi AS h_id, f.ps AS h_ps
  FROM f2 f LEFT JOIN n4 ON n4.fk = f.fk LEFT JOIN n5 ON n5.fk = f.fk LEFT JOIN n6 ON n6.fk = f.fk
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4, r.c5
FROM res r
ORDER BY r.h_d, r.h_id, r.h_ps
