"""Declarative dot-widgets: frozen spec shape and validation before user code."""

from __future__ import annotations

import json

import pytest

import squant as sq
from squant import widgets


@pytest.fixture(autouse=True)
def clean_registry():
    widgets.REGISTRY.clear()
    yield
    widgets.REGISTRY.clear()


def declare():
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
        outputs=[sq.Output("surface", "heatmap"), sq.Output("signal", "kpi")],
        refresh=sq.refresh_interval(300),
    )
    def volarb(figi, window, z, side, as_of):
        return {"surface": None, "signal": 1.0}

    return volarb


def test_spec_json_shape_matches_rust_contract() -> None:
    fn = declare()
    spec = json.loads(widgets.spec_json(fn._squant_widget))
    assert list(spec) == ["name", "title", "params", "outputs", "refresh", "run_label"]
    assert spec["refresh"] == {"type": "interval_seconds", "seconds": 300}
    assert spec["params"][1] == {
        "id": "window",
        "label": "Window",
        "kind": {"type": "integer", "min": 5, "max": 250},
        "default_json": "20",
        "required": True,
        "group": None,
    }
    assert spec["params"][2]["kind"] == {"type": "number", "min": 0.0, "max": 5.0, "step": 0.5}
    assert spec["outputs"][0] == {"id": "surface", "kind": "heatmap", "title": None, "tab": None, "select_param": None}


@pytest.mark.parametrize("name", ["volarb", "TOO_LONG_NAME_12345", "V", "1ABC", ".VOLARB"])
def test_invalid_names_rejected(name: str) -> None:
    with pytest.raises(ValueError):
        sq.widget(name=name, title="x", outputs=[sq.Output("t", "table")])


def test_invalid_declarations_rejected() -> None:
    with pytest.raises(ValueError):
        sq.widget(name="ABC", title="x", outputs=[])
    with pytest.raises(ValueError):
        sq.widget(name="ABC", title="x", outputs=[sq.Output("t", "table")], refresh=sq.refresh_interval(10))
    with pytest.raises(ValueError):
        sq.widget(
            name="ABC",
            title="x",
            params=[sq.Param("w", "W", sq.integer(1, 5), default=10)],
            outputs=[sq.Output("t", "table")],
        )


def test_params_validated_with_defaults() -> None:
    spec = declare()._squant_widget
    out = widgets.validate_params(spec, {"figi": "BBG000BLNNH6", "z": 1.5}, None)
    assert out == {"figi": "BBG000BLNNH6", "window": 20, "z": 1.5, "side": "long", "as_of": None}
    bad = [
        {"figi": "BBG000BLNNH6", "window": 1000},
        {"figi": "BBG000BLNNH7"},
        {"window": 20},
        {"figi": "BBG000BLNNH6", "z": 1.25},
        {"figi": "BBG000BLNNH6", "side": "flat"},
        {"figi": "BBG000BLNNH6", "extra": 1},
        {"figi": "BBG000BLNNH6", "window": True},
    ]
    for params in bad:
        with pytest.raises(ValueError):
            widgets.validate_params(spec, params, None)
    ceiling = 1_704_067_200_000_000_000  # 2024-01-01T00:00Z
    with pytest.raises(ValueError, match="ceiling"):
        widgets.validate_params(spec, {"figi": "BBG000BLNNH6", "as_of": "2024-06-01"}, ceiling)
    widgets.validate_params(spec, {"figi": "BBG000BLNNH6", "as_of": "2023-12-30T00:00:00Z"}, ceiling)


def test_a2_fields_validate() -> None:
    for kind in ("bar", "line", "radar", "choropleth"):
        sq.widget(name="NEWKIND", title="x", outputs=[sq.Output("o", kind)])
        widgets.REGISTRY.clear()
    with pytest.raises(ValueError, match="select_param"):
        sq.widget(name="ABC", title="x", outputs=[sq.Output("t", "table", select_param="missing")])
    with pytest.raises(ValueError, match="run_label"):
        sq.widget(name="ABC", title="x", outputs=[sq.Output("t", "table")], run_label="Thirteen chars")
    ok = sq.widget(
        name="ABC",
        title="x",
        params=[sq.Param("figi", "FIGI", sq.figi(), group="Instrument")],
        outputs=[sq.Output("t", "table", title="Rows", tab="Detail", select_param="figi")],
        run_label="GO",
    )(lambda figi: None)
    assert ok._squant_widget["run_label"] == "GO"
