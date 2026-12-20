using System.Net;
using Xunit;

namespace Contoso.Weather.Client.Tests;

public class ForecastClientTest
{
    private sealed class FakeHandler : HttpMessageHandler
    {
        protected override Task<HttpResponseMessage> SendAsync(HttpRequestMessage request, CancellationToken ct) =>
            Task.FromResult(new HttpResponseMessage(HttpStatusCode.OK)
            {
                Content = new StringContent("{\"tempC\":18}"),
            });
    }

    [Fact]
    public async Task ReadsTemperature()
    {
        var client = new ForecastClient(new HttpClient(new FakeHandler()) { BaseAddress = new Uri("https://example.test") });
        var forecast = await client.TodayAsync("Oslo");
        Assert.Equal(18, forecast.TemperatureC);
    }
}
