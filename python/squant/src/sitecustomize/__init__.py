"""Environment-level SQuant guard: imported by ``site`` in every interpreter of an env.

Installed as a top-level package by the ``squant`` wheel (SPEC-0009 §4.8 MF-3c). In an
environment provisioned by the Sentinel host (marked by ``<prefix>/squant-env.json``) it makes the
process non-dumpable (Linux, before anything else), switches ``shutil`` to path-based removal
(checked by the hook) and installs the sandbox audit hook from the frozen ``SQUANT_*``
variables; a process without ``SQUANT_HOOK_PROFILE`` runs in lockdown. In any other environment
(e.g. a developer checkout) it does nothing.
"""

import os as _os
import sys as _sys

if _sys.platform.startswith("linux"):
    try:
        import ctypes as _ctypes

        _ctypes.CDLL(None, use_errno=True).prctl(4, 0, 0, 0, 0)  # PR_SET_DUMPABLE, 0
    except (OSError, AttributeError):
        pass

if _os.path.exists(_os.path.join(_sys.prefix, "squant-env.json")):
    try:
        # Only the standard library is imported before the hook is armed (never
        # `squant/__init__`). Any failure here ends the process: a `.pth` import error does not
        # stop start-up, so an unguarded interpreter must never continue (SPEC-0009 §4.8 A2.1).
        from sitecustomize import _guard

        _guard.bootstrap_from_env()
    except BaseException:  # noqa: BLE001
        _os._exit(70)
