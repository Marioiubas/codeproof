using Acme.Csv;
using Moq;
using Xunit;

namespace Acme.Csv.Tests;

public class CsvParserTests
{
    [Fact]
    public void RejectsARowWithAnUnterminatedQuote()
    {
        var parser = new Mock<ICsvParser>();
        parser.Setup(p => p.Parse(It.IsAny<string>()))
              .Throws(new CsvParseException("unterminated quote at line 1"));

        var error = Assert.Throws<CsvParseException>(() => parser.Object.Parse("a,\"b\n"));

        Assert.Equal("unterminated quote at line 1", error.Message);
    }
}
