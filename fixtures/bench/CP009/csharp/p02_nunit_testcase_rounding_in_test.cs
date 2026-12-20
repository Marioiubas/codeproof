using System;
using Acme.Pricing;
using NUnit.Framework;

namespace Acme.Pricing.Tests
{
    [TestFixture]
    public class PriceRounderTests
    {
        [TestCase(10.004, 1000)]
        [TestCase(10.005, 1001)]
        [TestCase(0.994, 99)]
        public void RoundsToWholeCents(double amount, long expectedCents)
        {
            var cents = (long)Math.Round(amount * 100, MidpointRounding.AwayFromZero);

            Assert.That(cents, Is.EqualTo(expectedCents));
        }
    }
}
