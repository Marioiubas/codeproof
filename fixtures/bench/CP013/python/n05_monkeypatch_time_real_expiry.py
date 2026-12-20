import time

from auth.token import Token


def test_token_is_expired_after_ttl(monkeypatch):
    monkeypatch.setattr(time, "time", lambda: 1_000.0)
    token = Token(issued_at=0.0, ttl=600)

    assert token.is_expired() is True


def test_token_is_valid_within_ttl(monkeypatch):
    monkeypatch.setattr(time, "time", lambda: 100.0)
    token = Token(issued_at=0.0, ttl=600)

    assert token.is_expired() is False
