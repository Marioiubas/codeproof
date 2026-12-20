namespace NUnit.Framework.Tests.Assertions
{
    /// <summary>
    /// Tests of IgnoreException and Assert.Ignore
    /// </summary>
    [TestFixture]
    public class AssertIgnoreTests
    {
        [Test]
        public void ThrowsIgnoreException()
        {
            Assert.That(Assert.Ignore, Throws.TypeOf<IgnoreException>());
        }

        [Test]
        public void ThrowsIgnoreExceptionWithMessage()
        {
            Assert.That(() => Assert.Ignore("MESSAGE"), Throws.TypeOf<IgnoreException>().With.Message.EqualTo("MESSAGE"));
        }
    }
}
