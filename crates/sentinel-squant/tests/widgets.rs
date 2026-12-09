//! `.CMD` dot-widget runner and frozen `DotWidgetSpec` (SPEC-0009 §4.4, §4.11, §7).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stderr)]

mod common;

use arrow_array::{Array, Float64Array, StringArray};
use common::{limits, run, Ctx};
use sentinel_squant::{
    DotWidgetRunner, DotWidgetSpec, JobExit, JobKind, OutputKind, OutputSpec, ParamKind, ParamSpec,
    RefreshPolicy, SQuantError,
};
use serde_json::{json, Map, Value};

const VOLARB: &str = r#"
from pathlib import Path
import os
import pyarrow as pa
import squant as sq

@sq.widget(
    name="VOLARB",
    title="Volatility arbitrage",
    params=[
        sq.Param("figi", "FIGI", sq.figi()),
        sq.Param("window", "Window", sq.integer(5, 250), default=20),
        sq.Param("z", "Z-score", sq.number(0, 5, 0.5), required=False),
        sq.Param("side", "Side", sq.enum(["long", "short"]), default="long"),
        sq.Param("as_of", "As of", sq.as_of(), required=False),
    ],
    outputs=[
        sq.Output("surface", "heatmap", title="IV surface", select_param="figi"),
        sq.Output("signal", "kpi", tab="Signals"),
    ],
    refresh=sq.refresh_interval(300),
    run_label="GO",
)
def volarb(figi, window, z, side, as_of):
    (Path(os.environ["SENTINEL_SCRATCH_DIR"]) / "artifacts" / "volarb-called").write_text(figi)
    n = 2_000
    surface = pa.table({"strike": pa.array([float(i) for i in range(n)]), "iv": pa.array([0.2 + i / n for i in range(n)])})
    return {"surface": surface, "signal": float(window)}

@sq.widget(name="SMFT_KPI", title="KPI", outputs=[sq.Output("kpi", "text")], refresh=sq.refresh_on_param_change())
def smft():
    return "ok"
"#;

fn expected_volarb() -> DotWidgetSpec {
    let param = |id: &str, label: &str, kind, default: Option<&str>, required| ParamSpec {
        id: id.into(),
        label: label.into(),
        kind,
        default_json: default.map(str::to_owned),
        required,
        group: None,
    };
    DotWidgetSpec {
        name: "VOLARB".into(),
        title: "Volatility arbitrage".into(),
        params: vec![
            param("figi", "FIGI", ParamKind::Figi, None, true),
            param(
                "window",
                "Window",
                ParamKind::Integer {
                    min: Some(5),
                    max: Some(250),
                },
                Some("20"),
                true,
            ),
            param(
                "z",
                "Z-score",
                ParamKind::Number {
                    min: Some(0.0),
                    max: Some(5.0),
                    step: Some(0.5),
                },
                None,
                false,
            ),
            param(
                "side",
                "Side",
                ParamKind::Enum {
                    choices: vec!["long".into(), "short".into()],
                },
                Some("\"long\""),
                true,
            ),
            param("as_of", "As of", ParamKind::AsOf, None, false),
        ],
        outputs: vec![
            OutputSpec {
                id: "surface".into(),
                kind: OutputKind::Heatmap,
                title: Some("IV surface".into()),
                tab: None,
                select_param: Some("figi".into()),
            },
            OutputSpec {
                id: "signal".into(),
                kind: OutputKind::Kpi,
                title: None,
                tab: Some("Signals".into()),
                select_param: None,
            },
        ],
        refresh: RefreshPolicy::IntervalSeconds(300),
        run_label: Some("GO".into()),
    }
}

fn params(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dot_widgets_round_trip_validate_and_run() {
    let shared = require_env!();
    let ctx = Ctx::new(shared, |_| {});
    let project = ctx.project("widgetry", &[("widgets/volarb.py", VOLARB)]);
    let pool = ctx.pool("widgets", limits(512, 30_000, 1));
    let runner = DotWidgetRunner::new(pool.clone());
    let mut base = ctx.spec(JobKind::DotWidget {
        name: "VOLARB".into(),
    });
    base.project_root = Some(project.clone());

    // Python decorator -> JSON -> Rust struct, losslessly.
    let specs = runner.discover(base.clone()).await.unwrap();
    let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["SMFT_KPI", "VOLARB"]);
    let volarb = specs.iter().find(|s| s.name == "VOLARB").unwrap();
    assert_eq!(volarb, &expected_volarb());
    let raw = run(&pool, {
        let mut s = ctx.call(&project, "squant.widgets", "describe_project");
        s.project_root = Some(project.clone());
        s
    })
    .await;
    raw.assert_ok();
    let table = raw.output("widgets");
    let jsons = table
        .column_by_name("spec_json")
        .unwrap()
        .as_any()
        .downcast_ref::<StringArray>()
        .unwrap();
    for i in 0..jsons.len() {
        let python: Value = serde_json::from_str(jsons.value(i)).unwrap();
        let rust: Value = serde_json::from_str(
            &DotWidgetSpec::from_json(jsons.value(i))
                .unwrap()
                .to_json()
                .unwrap(),
        )
        .unwrap();
        assert_eq!(python, rust, "lossless JSON round trip");
    }

    // Invalid names and parameters are rejected before any user code runs.
    let marker = ctx
        .tmp
        .path()
        .join("squant_scratch")
        .join("widgetry")
        .join("artifacts")
        .join("volarb-called");
    for bad in [".volarb", ".TOO_LONG_NAME_12345"] {
        assert!(matches!(
            runner.run(bad, &Map::new(), base.clone()).await,
            Err(SQuantError::InvalidWidgetName(_))
        ));
    }
    for bad in [
        json!({"figi": "BBG000BLNNH6", "window": 1000}),
        json!({"figi": "BBG000BLNNH7"}),
        json!({"window": 20}),
        json!({"figi": "BBG000BLNNH6", "as_of": "2031-01-01"}),
    ] {
        assert!(matches!(
            runner.run(".VOLARB", &params(bad), base.clone()).await,
            Err(SQuantError::InvalidWidget { .. })
        ));
    }
    // Bypassing the Rust check, the Python runner still validates before calling user code.
    let mut direct = base.clone();
    direct.args_json = br#"{"figi": "BBG000BLNNH6", "window": 1000}"#.to_vec();
    let out = run(&pool, direct).await;
    assert!(
        matches!(&out.exit, JobExit::Error { kind, .. } if kind == "ValueError"),
        "{:?}",
        out.exit
    );
    assert!(
        !marker.exists(),
        "widget code must not run on invalid parameters"
    );

    // A valid invocation returns Arrow IPC batches for every declared output.
    let handle = runner
        .run(
            ".VOLARB",
            &params(json!({"figi": "BBG000BLNNH6", "z": 1.5})),
            base.clone(),
        )
        .await
        .unwrap();
    let out = common::Outcome::from(handle.collect().await);
    out.assert_ok();
    assert!(marker.exists());
    let surface = out.output("surface");
    assert_eq!(surface.num_rows(), 2_000);
    let signal = out.output("signal");
    let value = signal
        .column(0)
        .as_any()
        .downcast_ref::<Float64Array>()
        .unwrap()
        .value(0);
    assert!(
        (value - 20.0).abs() < f64::EPSILON,
        "default window applied"
    );
}
