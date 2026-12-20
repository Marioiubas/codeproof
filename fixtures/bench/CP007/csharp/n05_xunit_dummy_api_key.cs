using Acme.Support;
using Xunit;

namespace Acme.Support.Tests;

public class ApiKeyMaskTests
{
    [Fact]
    public void MasksAllButLastFourCharacters()
    {
        const string dummyKey = "sk-TESTONLY000000000000000000000000wxyz";

        var masked = ApiKeyMask.Apply(dummyKey);

        Assert.Equal("sk-********************************wxyz", masked);
    }
}
