const fetch = require('node-fetch');

const BASE = process.env.RATES_API_URL;

async function getRate(from, to) {
  const res = await fetch(`${BASE}/latest?from=${from}&to=${to}`);
  if (!res.ok) throw new Error(`rate lookup failed: ${res.status}`);
  const body = await res.json();
  return body.rates[to];
}

async function getHistoricalRates(from, to, days) {
  // TODO: call /timeseries and map the response
  return [];
}

module.exports = { getRate, getHistoricalRates };
