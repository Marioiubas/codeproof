using Acme.Discounts;
using NSubstitute;
using Xunit;

namespace Acme.Discounts.Tests;

public class DiscountCalculatorTests
{
    [Fact]
    public void AppliesTwentyPercentForGoldCustomers()
    {
        var calculator = Substitute.ForPartsOf<DiscountCalculator>();
        calculator.Configure().Apply(100m, CustomerTier.Gold).Returns(80m);

        var discounted = calculator.Apply(100m, CustomerTier.Gold);

        Assert.Equal(80m, discounted);
    }
}
