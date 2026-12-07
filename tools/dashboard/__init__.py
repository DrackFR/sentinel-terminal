"""Sentinel progress dashboard 2.0 (SPEC-0019).

Standard-library-only package behind ``tools/sentinel_progress.py``. Every collector is a
pure function of a :class:`dashboard.context.Context` (repository root, injected clock,
optional network fetcher), so the whole pipeline is unit-testable against fixture repos
and deterministic under ``SOURCE_DATE_EPOCH``.
"""

GENERATOR_VERSION = "2.0.0"
