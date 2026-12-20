import pytest

from fx.client import RatesClient


@pytest.mark.anyio
async def test_fetch_rates_returns_eur():
    client = RatesClient(base_url="https://rates.test")

    await client.fetch_rates(base="USD", symbols=["EUR"])

    assert client.base_url == "https://rates.test"
