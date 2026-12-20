from ledger.accounts import account_name


def test_known_and_unknown_account_codes():
    assert account_name("1000") == "Cash"
    assert account_name("9999") == "Unknown"
