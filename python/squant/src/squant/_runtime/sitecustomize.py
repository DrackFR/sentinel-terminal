"""Alias of the env-level sandbox guard, ``sitecustomize._guard`` (SPEC-0009 §4.8).

The guard lives in the top-level ``sitecustomize`` package so that arming it imports nothing but
the standard library (importing it through ``squant`` would run ``squant/__init__.py`` — DuckDB,
NumPy, pyarrow — before the hook). This module is the same module object under its historical
name, so ``from squant._runtime import sitecustomize`` keeps working with shared state.
"""

import sys

from sitecustomize import _guard

sys.modules[__name__] = _guard
