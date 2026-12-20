from svc.notifications.digest import group_for_digest
from svc.notifications.preferences import apply_unsubscribe, may_send


# @req(NOT-04)
def test_unsubscribe_disables_marketing_and_digest():
    prefs = apply_unsubscribe({"marketing": True, "digest_frequency": "weekly"}, "2026-02-01")
    assert prefs == {"marketing": False, "unsubscribed_at": "2026-02-01"}
    assert may_send("newsletter", prefs) is False


# @req(NOT-04)
def test_digest_groups_titles_per_user():
    events = [{"user": "ana", "title": "b"}, {"user": "ana", "title": "a"}]
    assert group_for_digest(events) == {"ana": ["a", "b"]}
