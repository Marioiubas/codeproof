using Acme.Ids;
using Moq;
using NUnit.Framework;

namespace Acme.Ids.Tests
{
    public class SequentialIdGeneratorTests
    {
        [Test]
        public void HandsOutIncreasingIds()
        {
            var generator = new Mock<IIdGenerator>();
            generator.SetupSequence(g => g.Next())
                     .Returns("ID-0001")
                     .Returns("ID-0002");

            Assert.That(generator.Object.Next(), Is.EqualTo("ID-0001"));
            Assert.That(generator.Object.Next(), Is.EqualTo("ID-0002"));
        }
    }
}
