"""Public SQuant exceptions."""

from __future__ import annotations

import errno


class ScratchQuotaExceeded(OSError):
    """The project's ``squant_scratch`` store is over its quota (host: ``ScratchQuotaExceeded``)."""

    def __init__(self, used: int, quota: int) -> None:
        super().__init__(errno.ENOSPC, f"ScratchQuotaExceeded: {used} bytes used of {quota} byte quota")
        self.used = used
        self.quota = quota
