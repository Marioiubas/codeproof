using Serilog.Sinks.File.Tests.Support;
using Serilog.Tests.Support;
using Xunit;
using System.Text;

namespace Serilog.Sinks.File.Tests;

public class FileLoggerConfigurationExtensionsTests
{
    static readonly string InvalidPath = new(Path.GetInvalidPathChars());

    [Fact]
    public void WhenWritingCreationExceptionsAreSuppressed()
    {
        new LoggerConfiguration()
            .WriteTo.File(InvalidPath)
            .CreateLogger();
    }
}
