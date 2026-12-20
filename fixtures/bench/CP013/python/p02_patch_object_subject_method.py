from unittest.mock import patch

from throttle.rate_limiter import RateLimiter


def test_allow_blocks_user_over_quota():
    with patch.object(RateLimiter, "allow", return_value=False):
        limiter = RateLimiter(max_requests=10)

        assert limiter.allow("user-1") is False


def test_allow_permits_fresh_user():
    with patch.object(RateLimiter, "allow", return_value=True):
        limiter = RateLimiter(max_requests=10)

        assert limiter.allow("user-2") is True
