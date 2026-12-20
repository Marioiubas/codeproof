using Xunit;

namespace Acme.Ids.Tests;

public class CorrelationIdTests
{
    [Fact]
    public void EveryCallProducesANewId()
    {
        Assert.NotEqual(CorrelationId.New(), CorrelationId.New());
    }
}
