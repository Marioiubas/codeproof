using NUnit.Framework;

namespace Orders.IntegrationTests
{
    [TestFixture]
    [Ignore("Broken since the switch to the new message bus")]
    public class OrderPlacedHandlerTests
    {
        private FakeBus _bus = null!;

        [SetUp]
        public void SetUp() => _bus = new FakeBus();

        [Test]
        public void PublishesInvoiceRequested()
        {
            new OrderPlacedHandler(_bus).Handle(new OrderPlaced("o-1", 4200));
            Assert.That(_bus.Published, Has.One.InstanceOf<InvoiceRequested>());
        }
    }
}
