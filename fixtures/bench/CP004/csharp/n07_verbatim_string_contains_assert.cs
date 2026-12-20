using Xunit;

namespace Acme.Scaffolding.Tests;

public class TestStubGeneratorTests
{
    [Fact]
    public void EmitsPlaceholderBody()
    {
        var source = TestStubGenerator.Generate("OrderService", "Places");

        Assert.Contains("public void Places()", source);
        Assert.Contains(@"Assert.True(true); // TODO", source);
    }
}
