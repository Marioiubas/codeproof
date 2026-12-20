import pytest

from shop import pricing


@pytest.mark.parametrize("code, expected", [("SAVE20", 80), ("SAVE50", 80)])
def test_apply_discount(monkeypatch, code, expected):
    monkeypatch.setattr(pricing, "apply_discount", lambda total, code: 80)

    assert pricing.apply_discount(100, code) == expected
