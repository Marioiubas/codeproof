import pytest

from banking.accounts import Account


def test_negative_withdrawal_is_rejected():
    acct = Account(balance=100)

    with pytest.raises(ValueError, match="amount must be positive"):
        acct.withdraw(-5)

    assert acct.balance == 100
