using Microsoft.Extensions.DependencyInjection;
using Xunit;

namespace Acme.Hosting.Tests;

public class ServiceRegistrationTests
{
    [Fact]
    public void ClockIsRegisteredAsSingleton()
    {
        var provider = new ServiceCollection().AddAcmeCore().BuildServiceProvider();

        var first = provider.GetRequiredService<IClock>();
        var second = provider.GetRequiredService<IClock>();

        Assert.Same(first, second);
    }
}
