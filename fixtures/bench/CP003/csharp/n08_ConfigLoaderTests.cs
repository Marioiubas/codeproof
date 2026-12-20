using Shouldly;
using Xunit;

namespace Tooling.Config.Tests;

public class ConfigLoaderTests
{
    [Fact]
    public void MissingRequiredKeyIsReported()
    {
        var loader = new ConfigLoader(Schema.Default);

        var ex = Should.Throw<ConfigException>(() => loader.Load("{ \"port\": 8080 }"));
        ex.Message.ShouldContain("host");
    }
}
