import pytest

from ledger.journal import UnbalancedEntry, post


# @req(LED-02)
def test_balanced_entry_posts():
    lines = [{"debit": "10.00", "credit": "0"}, {"debit": "0", "credit": "10.00"}]
    assert post(lines) == {"lines": 2, "amount": 10}


# @req(LED-02)
def test_unbalanced_entry_is_refused():
    with pytest.raises(UnbalancedEntry):
        post([{"debit": "10.00", "credit": "0"}])


# @req(LED-02)
def test_empty_entry_is_refused():
    with pytest.raises(UnbalancedEntry, match="empty"):
        post([])
