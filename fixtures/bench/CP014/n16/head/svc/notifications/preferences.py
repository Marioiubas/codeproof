TRANSACTIONAL = {"receipt", "password_reset", "security_alert"}


def may_send(kind, prefs):
    if kind in TRANSACTIONAL:
        return True
    return prefs.get("marketing", False) and not prefs.get("unsubscribed_at")


def apply_unsubscribe(prefs, when):
    updated = dict(prefs)
    updated["marketing"] = False
    updated["unsubscribed_at"] = when
    updated.pop("digest_frequency", None)
    return updated
