"""Sentinel SQuant Python SDK (``import squant as sq``).

Point-in-time data (``sq.macro``, ``sq.prices``), read-only production storage
(``sq.readonly_connection``), the per-project scratch store (``sq.scratch``), the running job
(``sq.context``) and declarative ``.CMD`` widgets (``@sq.widget``).
"""

from __future__ import annotations

# Exports are imported lazily (PEP 562): a worker reaches its `ready` frame right after the
# sandbox hook is armed, before DuckDB, NumPy and pyarrow are loaded (SPEC-0009 §4.8 A2.1, 5 s
# hand-off); `import squant as sq; sq.prices(...)` behaves as before.
_EXPORTS = {
    "ADJUSTMENTS": "squant.data",
    "Output": "squant.widgets",
    "Param": "squant.widgets",
    "ScratchQuotaExceeded": "squant.errors",
    "artifacts_dir": "squant._scratch",
    "as_of": "squant.widgets",
    "boolean": "squant.widgets",
    "context": "squant._runtime.job",
    "date_param": "squant.widgets",
    "enum": "squant.widgets",
    "figi": "squant.widgets",
    "integer": "squant.widgets",
    "macro": "squant.data",
    "number": "squant.widgets",
    "prices": "squant.data",
    "readonly_connection": "squant.data",
    "refresh_interval": "squant.widgets",
    "refresh_manual": "squant.widgets",
    "refresh_on_param_change": "squant.widgets",
    "scratch": "squant._scratch",
    "text": "squant.widgets",
    "timestamp": "squant.widgets",
    "universe": "squant.widgets",
    "widget": "squant.widgets",
    "write_artifact": "squant._scratch",
}


def __getattr__(name: str):
    module = _EXPORTS.get(name)
    if module is None:
        raise AttributeError(f"module 'squant' has no attribute {name!r}")
    import importlib

    value = getattr(importlib.import_module(module), name)
    globals()[name] = value
    return value


def __dir__() -> list[str]:
    return sorted(set(globals()) | set(_EXPORTS))


__version__ = "0.1.0"

__all__ = [
    "ADJUSTMENTS",
    "Output",
    "Param",
    "ScratchQuotaExceeded",
    "artifacts_dir",
    "as_of",
    "boolean",
    "context",
    "date_param",
    "enum",
    "figi",
    "integer",
    "macro",
    "number",
    "prices",
    "readonly_connection",
    "refresh_interval",
    "refresh_manual",
    "refresh_on_param_change",
    "scratch",
    "text",
    "timestamp",
    "universe",
    "widget",
    "write_artifact",
]
