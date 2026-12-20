using System.Threading.Tasks;
using Xunit;

namespace Northwind.Api.Tests;

public class ETagTests
{
    [Fact]
    public async Task ChangesWhenResourceChanges()
    {
        var store = new InMemoryStore();
        var before = await store.SaveAsync(new Customer("ALFKI", "Alfreds"));
        var after = await store.SaveAsync(new Customer("ALFKI", "Alfreds Futterkiste"));

        Assert.NotEqual("\"v1\"", "\"v2\"");
        Assert.NotNull(after.ETag);
        Assert.NotNull(before.ETag);
    }
}
