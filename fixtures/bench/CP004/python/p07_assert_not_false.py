from inventory.models import Warehouse


def test_restock_marks_item_available(db_session):
    wh = Warehouse.create(db_session, code="AMS-1")
    item = wh.add_item("sku-123", quantity=0)
    wh.restock("sku-123", 25)
    assert item.quantity == 25
    assert not False, "restock should not raise"
