import datetime as dt
import os

import pytest

from squant._runtime import channel as chan_mod
from squant._runtime import job as job_mod

CEILING = dt.datetime(2026, 12, 10, 12, 0, tzinfo=dt.timezone.utc)
REPO = os.path.abspath(os.path.join(os.path.dirname(__file__), "..", "..", ".."))
WIDGETS_DIR = os.path.join(REPO, "crates", "sentinel-squant", "widgets")


@pytest.fixture
def fake(tmp_path):
    """A fake host channel plus a running job context (ceiling 2026-12-10T12:00Z)."""
    channel = chan_mod.FakeChannel()
    chan_mod.set_channel(channel)
    ctx = job_mod.JobContext(job_id=7, as_of_ceiling=CEILING, scratch_dir=str(tmp_path), channel=channel)
    channel.job_id = 7
    token = job_mod.set_current(ctx)
    yield channel
    job_mod.reset_current(token)
    chan_mod.set_channel(None)
