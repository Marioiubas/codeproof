using System.Runtime.InteropServices;
using Xunit;

namespace Tooling.Tests;

public class ShellQuoteTests
{
    [SkippableFact]
    public void QuotesSpacesForCmdExe()
    {
        Skip.IfNot(RuntimeInformation.IsOSPlatform(OSPlatform.Windows), "cmd.exe quoting rules");
        Assert.Equal("\"a b\"", ShellQuote.ForCmd("a b"));
    }

    [Fact]
    public void QuotesSingleQuotesForPosixShell()
    {
        Assert.Equal("'it'\\''s'", ShellQuote.ForPosix("it's"));
    }
}
