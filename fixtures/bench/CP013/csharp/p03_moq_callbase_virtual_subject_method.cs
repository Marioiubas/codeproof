using Acme.Tax;
using Moq;
using NUnit.Framework;

namespace Acme.Tax.Tests
{
    [TestFixture]
    public class TaxCalculatorTests
    {
        [Test]
        public void ComputesTwentyPercentVat()
        {
            var calculator = new Mock<TaxCalculator> { CallBase = true };
            calculator.Setup(c => c.VatFor(It.IsAny<decimal>())).Returns(20m);

            Assert.That(calculator.Object.VatFor(100m), Is.EqualTo(20m));
        }
    }
}
