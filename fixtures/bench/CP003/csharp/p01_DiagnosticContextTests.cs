using Serilog.Extensions.Hosting.Tests.Support;
using Xunit;

namespace Serilog.Extensions.Hosting.Tests;

public class DiagnosticContextTests
{
    [Fact]
    public void SetIsSafeWhenNoContextIsActive()
    {
        var dc = new DiagnosticContext(Some.Logger());
        dc.Set(Some.String("name"), Some.Int32());
    }
}
