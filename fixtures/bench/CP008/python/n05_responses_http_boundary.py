import responses

from weather.client import forecast


@responses.activate
def test_forecast_converts_kelvin_and_picks_daily_max():
    responses.get(
        "https://api.weather.example/v1/forecast",
        json={"hourly": [{"temp_k": 290.15}, {"temp_k": 295.15}, {"temp_k": 293.15}]},
        status=200,
    )

    result = forecast(lat=52.5, lon=13.4)

    assert result.max_celsius == 22.0
    assert result.samples == 3
