import datetime as dt

import pytest


class FakeClock:
    def __init__(self, start: dt.datetime):
        self.now = start

    def __call__(self) -> dt.datetime:
        return self.now

    def advance(self, **kwargs) -> None:
        self.now += dt.timedelta(**kwargs)


@pytest.fixture
def fake_clock(monkeypatch):
    clock = FakeClock(dt.datetime(2024, 1, 1, 9, 0, tzinfo=dt.timezone.utc))
    monkeypatch.setattr("scheduler.core.utcnow", clock)
    return clock
