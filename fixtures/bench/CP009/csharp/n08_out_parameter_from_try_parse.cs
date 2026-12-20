using Acme.Money;
using Xunit;

namespace Acme.Money.Tests;

public class MoneyParsingTests
{
    [Fact]
    public void ParsesAmountAndCurrency()
    {
        var parsed = Money.TryParse("12.50 EUR", out var money);

        Assert.True(parsed);
        Assert.Equal(12.50m, money.Amount);
        Assert.Equal("EUR", money.Currency);
    }
}
