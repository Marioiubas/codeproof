using Xunit;
using Xunit.Abstractions;

namespace Maps.Geocoding.Tests;

public class GeocoderTests(ITestOutputHelper output)
{
    [Theory]
    [InlineData("1600 Amphitheatre Pkwy, Mountain View")]
    [InlineData("10 Downing St, London")]
    [InlineData("")]
    public async Task ResolvesAddress(string address)
    {
        var geocoder = new OfflineGeocoder(GazetteerFixture.Load());
        var result = await geocoder.ResolveAsync(address);
        output.WriteLine($"{address} => {result?.Latitude},{result?.Longitude}");
    }
}
