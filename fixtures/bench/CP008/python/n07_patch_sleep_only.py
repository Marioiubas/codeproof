from unittest.mock import patch

import pytest

from http_utils.retry import TransientError, call_with_backoff


def test_backoff_doubles_delay_until_success():
    attempts = iter([TransientError("503"), TransientError("503"), "ok"])

    def flaky():
        outcome = next(attempts)
        if isinstance(outcome, Exception):
            raise outcome
        return outcome

    with patch("http_utils.retry.time.sleep") as sleep:
        assert call_with_backoff(flaky, base_delay=0.5, max_attempts=5) == "ok"

    assert [c.args[0] for c in sleep.call_args_list] == [0.5, 1.0]


def test_backoff_gives_up_after_max_attempts():
    def always_fails():
        raise TransientError("503")

    with patch("http_utils.retry.time.sleep"), pytest.raises(TransientError):
        call_with_backoff(always_fails, base_delay=0.1, max_attempts=3)
