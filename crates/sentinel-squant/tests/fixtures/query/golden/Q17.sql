WITH
sq_rd AS (
  SELECT c.date AS d, c.eval_ts_ns AS tts, c.eval_ts_ns AS cut, bool_or(c.cal = 1) AS m1
  FROM sq_calendar c
  WHERE c.out AND c.cal IN (1)
  GROUP BY c.date, c.eval_ts_ns
),
ds_hold AS (
  SELECT x.holder_id, x.figi, x.report_date, x.quantity, x.weight, x.market_value, x.vintage_id, x.known_at
  FROM read_parquet('/sentinel/data/parquet/holdings_pit/**/*.parquet', hive_partitioning = false, union_by_name = true) x
  WHERE x.known_at <= $1::BIGINT AND x.holder_id = $2::VARCHAR
),
u1 AS (
  SELECT z.d, z.cut, z.figi, coalesce(z.weight, z.market_value / sum(z.market_value) OVER (PARTITION BY z.d, z.cut)) AS weight, z.quantity, z.market_value,
    CASE WHEN coalesce(z.weight, z.market_value / sum(z.market_value) OVER (PARTITION BY z.d, z.cut)) IS NULL THEN ['weight_unavailable'] END AS q
  FROM (SELECT y.*, dense_rank() OVER (PARTITION BY y.d, y.cut ORDER BY y.vka DESC, y.vintage_id DESC) AS vr
        FROM (SELECT r.d, r.cut, x.figi, x.weight, x.quantity, x.market_value, x.report_date, x.vintage_id, max(x.report_date) OVER (PARTITION BY r.d, r.cut) AS mrd, max(x.known_at) OVER (PARTITION BY r.d, r.cut, x.report_date, x.vintage_id) AS vka
              FROM sq_rd r JOIN ds_hold x ON x.holder_id = $2::VARCHAR AND x.known_at <= r.cut AND x.report_date <= r.d) y
        WHERE y.report_date = y.mrd) z
  WHERE z.vr = 1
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
  LEFT JOIN LATERAL (SELECT g.v, CAST(NULL AS DATE) AS dt, g.ka, CAST(NULL AS DATE) AS pe, CAST(NULL AS VARCHAR) AS vi, CAST(NULL AS VARCHAR) AS cu, CAST(NULL AS BIGINT) AS fy, CAST(NULL AS VARCHAR) AS fp, CAST(NULL AS VARCHAR[]) AS q FROM (SELECT y.sector AS v, y.known_at AS ka, y.valid_to FROM (SELECT m.sector, m.known_at, m.valid_from, m.valid_to, row_number() OVER (PARTITION BY m.valid_from ORDER BY m.known_at DESC) AS rn FROM ds_em m WHERE m.figi = f.figi AND m.known_at <= f.cut AND m.valid_from <= f.t) y WHERE y.rn = 1 ORDER BY y.valid_from DESC LIMIT 1) g WHERE g.valid_to IS NULL OR g.valid_to > f.t) s ON TRUE
),
n4 AS (
  SELECT f.fk, u.weight AS v, u.q AS q FROM f2 f LEFT JOIN u1 u ON u.d = f.t AND u.cut = f.cut AND u.figi = f.figi
),
grp AS (
  SELECT f.d, f.tts, n3.v AS k0, n4.v AS a0, n4.v AS a1, nullif(array_to_string(list_sort(list_distinct(flatten([coalesce(n3.q, []), coalesce(n4.q, []), coalesce(n4.q, [])]))), ','), '') AS q
  FROM f2 f LEFT JOIN n3 ON n3.fk = f.fk LEFT JOIN n4 ON n4.fk = f.fk
),
res AS (
  SELECT g.d AS c0, g.k0 AS c1, sum(g.a0) AS c2, count(g.a1) AS c3, nullif(array_to_string(list_sort(list_distinct(flatten(list(string_split(coalesce(g.q, ''), ','))))), ','), '') AS c4, g.d AS h_d
  FROM grp g
  GROUP BY g.d, g.tts, g.k0
)
SELECT r.c0, r.c1, r.c2, r.c3, r.c4
FROM res r
ORDER BY r.h_d, r.c1 NULLS LAST
