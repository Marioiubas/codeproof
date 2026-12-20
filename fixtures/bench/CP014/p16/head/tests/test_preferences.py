from svc.notifications.preferences import may_send


# @req(NOT-04)
def test_transactional_mail_ignores_preferences():
    assert may_send("receipt", {"marketing": False}) is True


# @req(NOT-04)
def test_marketing_requires_opt_in_and_no_unsubscribe():
    assert may_send("newsletter", {"marketing": True}) is True
    assert may_send("newsletter", {"marketing": True, "unsubscribed_at": "2026-02-01"}) is False
