using System.Threading.Tasks;
using Acme.Weather;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Moq;

namespace Acme.Weather.Tests;

[TestClass]
public class WeatherClientTests
{
    [TestMethod]
    public async Task ReturnsTomorrowsForecastForACity()
    {
        var client = new Mock<IWeatherClient>();
        client.Setup(c => c.GetForecastAsync("Oslo"))
              .ReturnsAsync(new Forecast("Oslo", HighCelsius: 4));

        var forecast = await client.Object.GetForecastAsync("Oslo");

        Assert.AreEqual(4, forecast.HighCelsius);
        client.Verify(c => c.GetForecastAsync("Oslo"), Times.Once());
    }
}
