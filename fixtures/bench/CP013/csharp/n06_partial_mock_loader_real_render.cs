using System.Collections.Generic;
using Acme.Reports;
using Moq;
using Xunit;

namespace Acme.Reports.Tests;

public class SalesReportTests
{
    [Fact]
    public void RendersRowsWithATotalLine()
    {
        var report = new Mock<SalesReport> { CallBase = true };
        report.Setup(r => r.LoadRows()).Returns(new List<SalesRow>
        {
            new("North", 120.5m),
            new("South", 79.5m),
        });

        var text = report.Object.Render();

        Assert.Equal("North  120.50\nSouth   79.50\nTotal  200.00\n", text);
    }
}
