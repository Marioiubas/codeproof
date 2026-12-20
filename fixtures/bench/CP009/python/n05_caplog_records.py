import logging

from ingest.loader import load_rows


def test_blank_rows_are_skipped_with_warning(caplog):
    rows = ["a,1", "", "b,2"]

    with caplog.at_level(logging.WARNING, logger="ingest"):
        load_rows(rows)

    messages = [r.getMessage() for r in caplog.records]
    assert messages == ["skipping blank row at line 2"]
