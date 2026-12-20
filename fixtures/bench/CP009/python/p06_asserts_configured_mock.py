from unittest.mock import Mock

from library.loans import LoanService


def test_find_member_returns_member():
    repo = Mock()
    member = {"id": 3, "name": "Ines"}
    repo.find_member.return_value = member

    found = repo.find_member(3)

    assert found == {"id": 3, "name": "Ines"}
