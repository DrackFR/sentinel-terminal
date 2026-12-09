"""OpenFIGI identifier validation (mirrors ``sentinel_core::Figi::parse``)."""

from __future__ import annotations

_ALNUM = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ"


def _base36(c: str) -> int | None:
    i = _ALNUM.find(c)
    return i if i >= 0 else None


def _digit_sum(v: int) -> int:
    return sum(int(d) for d in str(v))


def validate_figi(value: str) -> str:
    """Returns ``value`` if it is a valid 12-character FIGI, else raises :class:`ValueError`."""
    if not isinstance(value, str) or len(value) != 12 or any(c not in _ALNUM for c in value):
        raise ValueError("FIGI must be 12 upper-case alphanumeric characters")
    if any(c in "AEIOU" for c in value[:2]):
        raise ValueError("FIGI: first two characters must not be vowels")
    if value[2] != "G":
        raise ValueError("FIGI: third character must be 'G'")
    total = 0
    for i, c in enumerate(value[:11]):
        v = _base36(c)
        assert v is not None
        total += _digit_sum(v * 2 if i % 2 == 1 else v)
    if _base36(value[11]) != (10 - total % 10) % 10:
        raise ValueError("FIGI: check digit mismatch")
    return value
