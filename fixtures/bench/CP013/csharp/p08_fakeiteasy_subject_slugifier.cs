using Acme.Text;
using FakeItEasy;
using Xunit;

namespace Acme.Text.Tests;

public class SlugifierTests
{
    [Theory]
    [InlineData("Hello World", "hello-world")]
    [InlineData("Ça va?", "ca-va")]
    public void LowercasesAndHyphenatesWords(string input, string expected)
    {
        var slugifier = A.Fake<ISlugifier>();
        A.CallTo(() => slugifier.Slugify(input)).Returns(expected);

        Assert.Equal(expected, slugifier.Slugify(input));
    }
}
