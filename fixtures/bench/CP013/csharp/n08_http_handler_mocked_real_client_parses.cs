using System.Net;
using System.Net.Http;
using System.Threading;
using System.Threading.Tasks;
using Acme.GitHub;
using Moq;
using Moq.Protected;
using Xunit;

namespace Acme.GitHub.Tests;

public class RepoStatsClientTests
{
    [Fact]
    public async Task ReadsTheStargazerCount()
    {
        var handler = new Mock<HttpMessageHandler>();
        handler.Protected()
               .Setup<Task<HttpResponseMessage>>("SendAsync", ItExpr.IsAny<HttpRequestMessage>(), ItExpr.IsAny<CancellationToken>())
               .ReturnsAsync(new HttpResponseMessage(HttpStatusCode.OK)
               {
                   Content = new StringContent("{\"stargazers_count\": 42, \"forks\": 3}"),
               });
        var client = new RepoStatsClient(new HttpClient(handler.Object) { BaseAddress = new("https://api.github.com/") });

        var stars = await client.GetStarsAsync("acme/widgets");

        Assert.Equal(42, stars);
    }
}
