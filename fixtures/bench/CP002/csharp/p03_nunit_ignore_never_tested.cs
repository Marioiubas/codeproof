namespace NUnit.Framework.Tests.Internal.Filters
{
    [TestFixture(TestFilterTests.DUMMY_CLASS, false)]
    [TestFixture("Dummy", true)]
    public class FullNameFilterTests : TestFilterTests
    {
        [Test]
        [Ignore("Previously this didn't have a Test attribute and hence was never tested")]
        public void ExplicitMatchTest()
        {
            Assert.Multiple(() =>
            {
                Assert.That(_filter.IsExplicitMatch(TopLevelSuite));
                Assert.That(_filter.IsExplicitMatch(DummyFixtureSuite));
                Assert.That(_filter.IsExplicitMatch(DummyFixtureSuite.Tests[0]), Is.False);

                Assert.That(_filter.IsExplicitMatch(AnotherFixtureSuite), Is.False);
            });
        }
    }
}
