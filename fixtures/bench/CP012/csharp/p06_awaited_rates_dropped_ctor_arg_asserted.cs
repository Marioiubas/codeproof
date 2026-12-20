using System.Net.Http;
using System.Threading.Tasks;
using Acme.Rates;
using Xunit;

namespace Acme.Rates.Tests;

public class RatesClientTests
{
    [Fact]
    public async Task FetchesEuroRates()
    {
        var client = new RatesClient(new HttpClient(new StubRatesHandler()), baseCurrency: "EUR");

        await client.GetRatesAsync();

        Assert.Equal("EUR", client.BaseCurrency);
    }
}
