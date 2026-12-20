using NUnit.Framework;

namespace Contoso.Validation.Tests
{
    public class IbanValidatorTests
    {
        [TestCase("DE89370400440532013000", true)]
        [TestCase("DE00370400440532013000", false)]
        public void Validates(string iban, bool expected)
        {
            Assert.AreEqual(expected, IbanValidator.IsValid(iban));
            Assert.That(IbanValidator.IsValid("GB82WEST12345698765432"), Is.EqualTo(true));
        }
    }
}
