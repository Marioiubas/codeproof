using FluentAssertions;
using NUnit.Framework;

namespace Billing.Tests;

public class CurrencyFormatterTests
{
    [Test]
    public void FormatsSwissFrancsWithApostropheGrouping()
    {
        var formatter = new CurrencyFormatter(new CultureInfo("de-CH"));

        formatter.Format(1234567.5m, "CHF").Should().Be("CHF 1’234’567.50");
    }
}
