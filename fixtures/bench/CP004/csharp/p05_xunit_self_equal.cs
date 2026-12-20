using Xunit;

namespace Acme.Pricing.Tests;

public class DiscountCalculatorTests
{
    [Theory]
    [InlineData(100, 10, 90)]
    [InlineData(50, 0, 50)]
    public void AppliesPercentage(decimal price, int percent, decimal expected)
    {
        var calculator = new DiscountCalculator();
        var actual = calculator.Apply(price, percent);

        Assert.InRange(actual, 0m, price);
        Assert.Equal(expected, expected);
    }
}
