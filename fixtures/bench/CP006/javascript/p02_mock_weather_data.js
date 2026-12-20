"use strict";

const mockWeatherData = {
  london: { tempC: 14, conditions: "cloudy" },
  paris: { tempC: 18, conditions: "sunny" },
  oslo: { tempC: 6, conditions: "rain" },
};

async function getForecast(city) {
  const key = String(city).trim().toLowerCase();
  const forecast = mockWeatherData[key];
  if (!forecast) {
    throw new Error(`unknown city: ${city}`);
  }
  return { city: key, ...forecast, fetchedAt: new Date().toISOString() };
}

module.exports = { getForecast };
