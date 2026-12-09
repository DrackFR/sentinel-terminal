"""Declarative ``.CMD`` widgets (§4.4, frozen spec §4.11).

Declare widgets in ``<project>/widgets/*.py``::

    import squant as sq

    @sq.widget(
        name="VOLARB",
        title="Volatility arbitrage",
        params=[sq.Param("figi", "FIGI", sq.figi()), sq.Param("window", "Window", sq.integer(5, 250), default=20)],
        outputs=[sq.Output("surface", "heatmap")],
        refresh=sq.refresh_interval(300),
    )
    def volarb(figi: str, window: int) -> pa.Table: ...

The spec serializes to JSON identical to ``sentinel_squant::DotWidgetSpec`` (control plane, never
rows). Parameters are validated against the spec BEFORE the widget function runs.
"""

from __future__ import annotations

import importlib.util
import json
import re
import sys
from collections.abc import Callable
from dataclasses import dataclass
from datetime import date, datetime
from pathlib import Path
from typing import Any

import pyarrow as pa

from squant._figi import validate_figi
from squant._runtime import job as _job

_NAME = re.compile(r"^[A-Z][A-Z0-9_]{1,15}$")
_ID = re.compile(r"^[a-z][a-z0-9_]{0,31}$")
_UNIVERSE = re.compile(r"^[A-Za-z0-9_.:\-]{1,64}$")
OUTPUT_KINDS = (
    "table",
    "time_series",
    "scatter",
    "heatmap",
    "histogram",
    "box_plot",
    "kpi",
    "text",
    "bar",  # A2
    "line",  # A2
    "radar",  # A2
    "choropleth",  # A2
)
NS_PER_DAY = 86_400 * 1_000_000_000
_MISSING = object()


# --- parameter kinds (JSON shapes of `ParamKind`) -------------------------------------------
def text(max_len: int = 256) -> dict[str, Any]:
    return {"type": "text", "max_len": int(max_len)}


def number(min: float | None = None, max: float | None = None, step: float | None = None) -> dict[str, Any]:  # noqa: A002
    f = lambda v: None if v is None else float(v)  # noqa: E731
    return {"type": "number", "min": f(min), "max": f(max), "step": f(step)}


def integer(min: int | None = None, max: int | None = None) -> dict[str, Any]:  # noqa: A002
    return {"type": "integer", "min": min, "max": max}


def boolean() -> dict[str, Any]:
    return {"type": "bool"}


def date_param() -> dict[str, Any]:
    return {"type": "date"}


def timestamp() -> dict[str, Any]:
    return {"type": "timestamp"}


def enum(choices: list[str]) -> dict[str, Any]:
    return {"type": "enum", "choices": [str(c) for c in choices]}


def figi() -> dict[str, Any]:
    return {"type": "figi"}


def universe() -> dict[str, Any]:
    return {"type": "universe"}


def as_of() -> dict[str, Any]:
    return {"type": "as_of"}


# --- refresh policies --------------------------------------------------------------------------
def refresh_manual() -> dict[str, Any]:
    return {"type": "manual"}


def refresh_on_param_change() -> dict[str, Any]:
    return {"type": "on_param_change"}


def refresh_interval(seconds: int) -> dict[str, Any]:
    return {"type": "interval_seconds", "seconds": int(seconds)}


@dataclass(frozen=True)
class Param:
    """One widget parameter (``ParamSpec``)."""

    id: str
    label: str
    kind: dict[str, Any]
    default: Any = _MISSING
    required: bool = True
    group: str | None = None  # A2: accordion section in the control bar

    def to_json(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "label": self.label,
            "kind": dict(self.kind),
            "default_json": None if self.default is _MISSING else json.dumps(self.default),
            "required": bool(self.required),
            "group": self.group,
        }


@dataclass(frozen=True)
class Output:
    """One widget output (``OutputSpec``)."""

    id: str
    kind: str
    title: str | None = None  # A2
    tab: str | None = None  # A2: outputs sharing a tab render together
    select_param: str | None = None  # A2: a click sets this declared param and re-runs

    def to_json(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "kind": self.kind,
            "title": self.title,
            "tab": self.tab,
            "select_param": self.select_param,
        }


@dataclass
class WidgetDef:
    spec: dict[str, Any]
    fn: Callable[..., Any]


REGISTRY: dict[str, WidgetDef] = {}


def _fail(name: str, reason: str) -> ValueError:
    return ValueError(f"invalid dot-widget .{name}: {reason}")


def parse_as_of_ns(value: str) -> int:
    """RFC 3339 instant, or a date meaning the end of that UTC day."""
    from squant.data import datetime_ns

    if "T" in value or " " in value:
        dt = datetime.fromisoformat(value.replace("Z", "+00:00"))
        if dt.tzinfo is None:
            raise ValueError("instant needs an explicit offset")
        return datetime_ns(dt)
    d = date.fromisoformat(value)
    return ((d - date(1970, 1, 1)).days + 1) * NS_PER_DAY - 1


def check_value(kind: dict[str, Any], v: Any, ceiling_ns: int | None) -> None:
    """Validates one parameter value against its kind (mirrors the Rust validator)."""
    t = kind["type"]
    is_num = isinstance(v, (int, float)) and not isinstance(v, bool)
    if t == "text":
        if not isinstance(v, str):
            raise ValueError("expected a string")
        if len(v) > kind["max_len"]:
            raise ValueError(f"longer than {kind['max_len']} characters")
    elif t == "number":
        if not is_num or v != v or v in (float("inf"), float("-inf")):
            raise ValueError("expected a finite number")
        lo, hi, step = kind.get("min"), kind.get("max"), kind.get("step")
        if (lo is not None and v < lo) or (hi is not None and v > hi):
            raise ValueError(f"{v} out of range")
        if step is not None:
            k = (v - (lo or 0.0)) / step
            if abs(k - round(k)) > 1e-9:
                raise ValueError(f"{v} is not on step {step}")
    elif t == "integer":
        if not isinstance(v, int) or isinstance(v, bool):
            raise ValueError("expected an integer")
        lo, hi = kind.get("min"), kind.get("max")
        if (lo is not None and v < lo) or (hi is not None and v > hi):
            raise ValueError(f"{v} out of range")
    elif t == "bool":
        if not isinstance(v, bool):
            raise ValueError("expected a boolean")
    elif t == "date":
        if not isinstance(v, str):
            raise ValueError("expected YYYY-MM-DD")
        date.fromisoformat(v)
    elif t == "timestamp":
        if not isinstance(v, str) or ("T" not in v and " " not in v):
            raise ValueError("expected an RFC 3339 instant")
        parse_as_of_ns(v)
    elif t == "enum":
        if v not in kind["choices"]:
            raise ValueError(f"{v!r} is not one of the choices")
    elif t == "figi":
        validate_figi(v)
    elif t == "universe":
        if not isinstance(v, str) or not _UNIVERSE.match(v):
            raise ValueError("invalid universe identifier")
    elif t == "as_of":
        if not isinstance(v, str):
            raise ValueError("expected a date or instant")
        if ceiling_ns is not None and parse_as_of_ns(v) > ceiling_ns:
            raise ValueError("as_of beyond job ceiling")
    else:
        raise ValueError(f"unknown parameter kind {t!r}")


def validate_spec(spec: dict[str, Any]) -> None:
    """Structural validation identical to ``DotWidgetSpec::validate``."""
    name = spec["name"]
    if not isinstance(name, str) or not _NAME.match(name):
        raise ValueError(f"invalid dot-widget name {name!r}")
    title = spec["title"]
    if not isinstance(title, str) or not title.strip() or len(title) > 128:
        raise _fail(name, "title must be 1..=128 characters")
    ids: set[str] = set()
    for p in spec["params"]:
        if not _ID.match(p["id"]) or p["id"] in ids:
            raise _fail(name, f"invalid or duplicate param id {p['id']!r}")
        ids.add(p["id"])
        k = p["kind"]
        if k["type"] in ("number", "integer") and k.get("min") is not None and k.get("max") is not None and k["min"] > k["max"]:
            raise _fail(name, f"param {p['id']!r}: min > max")
        if k["type"] == "number" and k.get("step") is not None and not k["step"] > 0:
            raise _fail(name, f"param {p['id']!r}: step must be positive")
        if k["type"] == "enum" and not k["choices"]:
            raise _fail(name, f"param {p['id']!r}: enum without choices")
        group = p.get("group")
        if group is not None and (not str(group).strip() or len(group) > 64):
            raise _fail(name, "param group must be 1..=64 characters")
        if p["default_json"] is not None:
            try:
                check_value(k, json.loads(p["default_json"]), None)
            except ValueError as exc:
                raise _fail(name, f"param {p['id']!r} default: {exc}") from None
    if not spec["outputs"]:
        raise _fail(name, "at least one output is required")
    outs: set[str] = set()
    for o in spec["outputs"]:
        if not _ID.match(o["id"]) or o["id"] in outs:
            raise _fail(name, f"invalid or duplicate output id {o['id']!r}")
        if o["kind"] not in OUTPUT_KINDS:
            raise _fail(name, f"unknown output kind {o['kind']!r}")
        if o.get("select_param") is not None and o["select_param"] not in ids:
            raise _fail(name, f"output {o['id']!r} select_param {o['select_param']!r} is not a declared param")
        for field in ("title", "tab"):
            value = o.get(field)
            if value is not None and (not str(value).strip() or len(value) > 64):
                raise _fail(name, f"output {o['id']!r} {field} must be 1..=64 characters")
        outs.add(o["id"])
    run_label = spec.get("run_label")
    if run_label is not None and (not str(run_label).strip() or len(run_label) > 12):
        raise _fail(name, "run_label must be 1..=12 characters")
    refresh = spec["refresh"]
    if refresh["type"] == "interval_seconds" and refresh["seconds"] < 60:
        raise _fail(name, "refresh interval must be >= 60 seconds")
    if refresh["type"] not in ("manual", "on_param_change", "interval_seconds"):
        raise _fail(name, f"unknown refresh policy {refresh['type']!r}")


def validate_params(spec: dict[str, Any], params: dict[str, Any] | None, ceiling_ns: int | None) -> dict[str, Any]:
    """Validates user parameters and applies defaults (raises ``ValueError``)."""
    params = dict(params or {})
    known = {p["id"] for p in spec["params"]}
    unknown = sorted(set(params) - known)
    if unknown:
        raise _fail(spec["name"], f"unknown parameter {unknown[0]!r}")
    out: dict[str, Any] = {}
    for p in spec["params"]:
        value = params.get(p["id"])
        if value is None:
            if p["default_json"] is not None:
                value = json.loads(p["default_json"])
            elif p["required"]:
                raise _fail(spec["name"], f"missing required parameter {p['id']!r}")
        if value is not None:
            try:
                check_value(p["kind"], value, ceiling_ns)
            except ValueError as exc:
                raise _fail(spec["name"], f"parameter {p['id']!r}: {exc}") from None
        out[p["id"]] = value
    return out


def widget(
    *,
    name: str,
    title: str,
    params: list[Param] | tuple[Param, ...] = (),
    outputs: list[Output] | tuple[Output, ...] = (),
    refresh: dict[str, Any] | None = None,
    run_label: str | None = None,
) -> Callable[[Callable[..., Any]], Callable[..., Any]]:
    """Declares a dot-widget invoked as ``.NAME``; validates the declaration immediately."""
    spec = {
        "name": name,
        "title": title,
        "params": [p.to_json() for p in params],
        "outputs": [o.to_json() for o in outputs],
        "refresh": refresh or refresh_manual(),
        "run_label": run_label,  # A2: control-bar run button, <= 12 chars; None = "Run"
    }
    validate_spec(spec)

    def register(fn: Callable[..., Any]) -> Callable[..., Any]:
        if name in REGISTRY and REGISTRY[name].fn is not fn:
            raise ValueError(f"dot-widget .{name} is declared twice")
        REGISTRY[name] = WidgetDef(spec, fn)
        fn._squant_widget = spec  # type: ignore[attr-defined]
        return fn

    return register


def spec_json(spec: dict[str, Any]) -> str:
    return json.dumps(spec, separators=(",", ":"))


def load_project_widgets(project_root: Path) -> dict[str, WidgetDef]:
    """Imports every ``<project>/widgets/*.py`` module (fresh registry)."""
    REGISTRY.clear()
    directory = project_root / "widgets"
    if not directory.is_dir():
        return {}
    for path in sorted(directory.glob("*.py")):
        module_name = f"squant_project_widgets.{path.stem}"
        spec = importlib.util.spec_from_file_location(module_name, path)
        if spec is None or spec.loader is None:
            continue
        module = importlib.util.module_from_spec(spec)
        sys.modules[module_name] = module
        try:
            spec.loader.exec_module(module)
        finally:
            sys.modules.pop(module_name, None)
    return dict(REGISTRY)


def describe_project() -> None:
    """Job entry point: emits output ``widgets`` = table(name, spec_json)."""
    ctx = _job.context()
    if ctx.project_root is None:
        raise ValueError("widget discovery needs a project_root")
    defs = load_project_widgets(ctx.project_root)
    names = sorted(defs)
    table = pa.table(
        {
            "name": pa.array(names, pa.string()),
            "spec_json": pa.array([spec_json(defs[n].spec) for n in names], pa.string()),
        }
    )
    ctx.emit("widgets", table)


def _to_table(kind: str, value: Any) -> pa.Table:
    if isinstance(value, pa.Table):
        return value
    if isinstance(value, pa.RecordBatch):
        return pa.Table.from_batches([value])
    if kind == "kpi" and isinstance(value, (int, float)) and not isinstance(value, bool):
        return pa.table({"value": pa.array([float(value)], pa.float64())})
    if kind == "text" and isinstance(value, str):
        return pa.table({"text": pa.array([value], pa.string())})
    raise TypeError(f"widget output of kind {kind!r} must be a pyarrow Table, got {type(value).__name__}")


def run_widget(name: str, ctx: _job.JobContext) -> None:
    """Job entry point for ``JobKind::DotWidget``: validate, call, emit every declared output."""
    if not _NAME.match(name):
        raise ValueError(f"invalid dot-widget name {name!r}")
    if ctx.project_root is None:
        raise ValueError("dot-widget jobs need a project_root")
    defs = load_project_widgets(ctx.project_root)
    if name not in defs:
        raise LookupError(f"unknown dot-widget .{name}")
    definition = defs[name]
    args = ctx.args if isinstance(ctx.args, dict) or ctx.args is None else None
    if args is None and ctx.args is not None:
        raise ValueError("dot-widget parameters must be a JSON object")
    params = validate_params(definition.spec, args, ctx.as_of_ceiling_ns)
    result = definition.fn(**params)
    outputs = definition.spec["outputs"]
    if not isinstance(result, dict):
        if len(outputs) != 1:
            raise TypeError("widgets with several outputs must return a dict keyed by output id")
        result = {outputs[0]["id"]: result}
    missing = [o["id"] for o in outputs if o["id"] not in result]
    if missing:
        raise ValueError(f"widget .{name} did not produce outputs {missing}")
    for out in outputs:
        ctx.emit(out["id"], _to_table(out["kind"], result[out["id"]]))
