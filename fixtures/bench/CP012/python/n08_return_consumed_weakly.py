import pytest

from banking.iban import validate_iban


@pytest.mark.parametrize("iban", ["DE89370400440532013000", "GB29NWBK60161331926819"])
def test_known_good_ibans_validate(iban):
    assert validate_iban(iban) is not None
