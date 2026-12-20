import pytest

from exporter.parquet import write_parquet


@pytest.mark.skip(reason="pyarrow wheels missing for this platform; tracked in #412")
def test_write_parquet_roundtrip(tmp_path):
    write_parquet([{"id": 1}], tmp_path / "out.parquet")
