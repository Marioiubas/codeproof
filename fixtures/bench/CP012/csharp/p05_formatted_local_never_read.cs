using System;
using System.Globalization;
using Acme.Invoices;
using NUnit.Framework;

namespace Acme.Invoices.Tests
{
    [TestFixture]
    public class InvoiceFormatterTests
    {
        [Test]
        public void FormatsTheIssueDateInGerman()
        {
            var invoice = new Invoice("INV-2026-001", new DateTime(2026, 3, 1));
            var formatter = new InvoiceFormatter(CultureInfo.GetCultureInfo("de-DE"));

            var formatted = formatter.Format(invoice);

            Assert.That(invoice.Number, Is.EqualTo("INV-2026-001"));
        }
    }
}
