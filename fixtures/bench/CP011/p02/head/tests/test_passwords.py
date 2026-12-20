from accounts.passwords import classify_password


# @req(ACC-04)
def test_long_mixed_case_password_is_ok():
    assert classify_password("Correct-Horse-9") == "ok"
    assert classify_password("Another-Long-Phrase") == "ok"
