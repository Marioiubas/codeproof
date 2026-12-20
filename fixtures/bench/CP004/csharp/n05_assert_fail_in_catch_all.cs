using System;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Fabrikam.Parsing.Tests
{
    [TestClass]
    public class DateParserTests
    {
        [TestMethod]
        public void ThrowsFormatExceptionForGarbage()
        {
            try
            {
                DateParser.Parse("31/31/2031");
                Assert.Fail("expected FormatException");
            }
            catch (FormatException ex)
            {
                StringAssert.Contains(ex.Message, "month");
            }
        }
    }
}
