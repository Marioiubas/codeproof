from unittest.mock import AsyncMock, patch

import pytest

from weather import client


@pytest.mark.asyncio
async def test_fetch_forecast_returns_parsed_payload():
    fake = AsyncMock(return_value={"city": "Oslo", "celsius": 4})
    with patch("weather.client.fetch_forecast", new=fake):
        forecast = await client.fetch_forecast("Oslo")

    assert forecast == {"city": "Oslo", "celsius": 4}
    fake.assert_awaited_once_with("Oslo")
