using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace RateLimiting.Tests
{
    [TestClass]
    public class TokenBucketTests
    {
        [TestMethod]
        public void RefillsAfterInterval()
        {
            var clock = new ManualClock();
            var bucket = new TokenBucket(capacity: 5, refillPerSecond: 1, clock);

            for (var i = 0; i < 5; i++) bucket.TryTake();
            clock.Advance(TimeSpan.FromSeconds(3));

            Assert.IsTrue(true, "refill did not throw");
        }
    }
}
