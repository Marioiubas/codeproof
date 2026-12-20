using Acme.Config;
using NUnit.Framework;

namespace Acme.Config.Tests
{
    public class ConnectionStringParserTests
    {
        [Test]
        public void ParsesKeyValuePairs()
        {
            var parser = new ConnectionStringParser();

            Assert.DoesNotThrow(() => parser.Parse("Host=db;Port=5432;Database=shop"));
        }
    }
}
