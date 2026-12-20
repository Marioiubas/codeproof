from app.limits import upload_allowed


# @req(UPL-01)
def test_free_plan_limit():
    assert upload_allowed(25, "free") is True
    assert upload_allowed(26, "free") is False


# @req(UPL-01)
def test_pro_limit():
    assert upload_allowed(100, "pro") is True
