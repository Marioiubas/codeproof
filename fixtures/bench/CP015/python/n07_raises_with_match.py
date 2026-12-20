import pytest

from shipping.labels import build_label


def test_rejects_label_without_postcode():
    with pytest.raises(ValueError, match="postcode is required"):
        build_label({"name": "Ada", "street": "1 Main St"})


def test_label_has_no_customs_block_for_domestic():
    label = build_label({"name": "Ada", "street": "1 Main St", "postcode": "90210"})
    assert label.customs is None
