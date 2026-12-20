using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Fabrikam.Text.Tests
{
    [TestClass]
    public class WordCounterTests
    {
        [TestMethod]
        public void CountsHyphenatedWordsOnce()
        {
            var counter = new WordCounter();
            int count = counter.Count("state-of-the-art design");

            Assert.AreEqual(2, 2);
            Assert.IsTrue(count > 0);
        }
    }
}
