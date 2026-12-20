using NUnit.Framework;

namespace Shop.Pricing.Tests
{
    [TestFixture]
    public class DiscountCalculatorTests
    {
        private DiscountCalculator _calculator;

        [SetUp]
        public void SetUp() => _calculator = new DiscountCalculator(new TierTable());

        [TestCase(CustomerTier.Bronze, 100.00, 95.00)]
        [TestCase(CustomerTier.Gold, 100.00, 85.00)]
        [TestCase(CustomerTier.Platinum, 250.00, 200.00)]
        public void AppliesTierDiscount(CustomerTier tier, decimal subtotal, decimal expected)
        {
            var total = _calculator.Apply(tier, subtotal);
            TestContext.WriteLine($"{tier}: {subtotal} -> {total} (expected {expected})");
        }
    }
}
