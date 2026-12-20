using Microsoft.Extensions.Configuration;
using Serilog.Events;
using Serilog.Settings.Configuration.Tests.Support;

namespace Serilog.Settings.Configuration.Tests;

public class LoggerConfigurationExtensionsTests
{
    [Fact]
    public void ReadFromConfigurationShouldNotThrowOnEmptyConfiguration()
    {
        Action act = () => new LoggerConfiguration().ReadFrom.Configuration(new ConfigurationBuilder().Build());

        // should not throw
        act();
    }
}
