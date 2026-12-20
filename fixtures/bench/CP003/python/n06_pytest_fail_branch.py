import pytest

from scheduler.cron import next_fire_time, CronSyntaxError


@pytest.mark.parametrize("expr", ["* * * * *", "*/5 9-17 * * 1-5", "0 0 1 1 *"])
def test_valid_expressions_parse(expr, frozen_now):
    try:
        next_fire_time(expr, after=frozen_now)
    except CronSyntaxError as exc:
        pytest.fail(f"{expr!r} rejected: {exc}")
