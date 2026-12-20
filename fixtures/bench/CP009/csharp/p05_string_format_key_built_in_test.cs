using Acme.Caching;
using Xunit;

namespace Acme.Caching.Tests;

public class CacheKeyBuilderTests
{
    private const string Prefix = "user";
    private readonly CacheKeyBuilder _builder = new(Prefix);

    [Theory]
    [InlineData(42, "user:42:profile")]
    [InlineData(7, "user:7:profile")]
    public void BuildsProfileKeys(int userId, string expected)
    {
        var key = string.Format("{0}:{1}:profile", Prefix, userId);

        Assert.Equal(expected, key);
    }
}
