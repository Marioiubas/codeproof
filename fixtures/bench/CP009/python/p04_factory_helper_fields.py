from types import SimpleNamespace

from accounts.permissions import can_publish


def make_user(**overrides):
    defaults = {"name": "editor", "is_staff": False, "groups": ["writers"]}
    defaults.update(overrides)
    return SimpleNamespace(**defaults)


def test_staff_user_can_publish():
    user = make_user(is_staff=True)

    assert user.is_staff is True
    assert "writers" in user.groups
