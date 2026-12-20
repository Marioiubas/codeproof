const assert = require('assert');
const sinon = require('sinon');
const httpClient = require('../src/httpClient');
const weather = require('../src/weather');

describe('weather.getForecast', function () {
  afterEach(() => sinon.restore());

  it('converts kelvin to celsius and rounds', async function () {
    sinon.stub(httpClient, 'get').resolves({ main: { temp: 293.65 }, name: 'Oslo' });

    const forecast = await weather.getForecast('Oslo');

    assert.deepStrictEqual(forecast, { city: 'Oslo', celsius: 20.5 });
    sinon.assert.calledOnceWithExactly(httpClient.get, '/weather?q=Oslo');
  });
});
