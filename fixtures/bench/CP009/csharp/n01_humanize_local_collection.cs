using Humanizer;
using Xunit;

[UseCulture("en")]
public class CollectionHumanizeTests
{
    static readonly object?[] NullObjects = [null, null];
    static readonly int[] CollectionPair = [1, 2];
    static readonly int[] CollectionTriple = [1, 2, 3];
    static readonly string[] ThreeStrings = ["A", "B", "C"];
    static readonly int?[] NullableInts = [1, null, 3];
    static readonly string[] StringsWithEmptyItem = ["A", " ", "C"];
    static readonly string[] StringsWithWhitespace = ["A", "  B  ", "C"];

    [Fact]
    public void HumanizeReturnsOnlyNameWhenCollectionContainsOneItem()
    {
        var collection = new List<string> { "A String" };

        Assert.Equal("A String", collection.Humanize());
    }

    [Fact]
    public void HumanizeUsesSeparatorWhenMoreThanOneItemIsInCollection()
    {
        var collection = new List<string>
        {
            "A String",
            "Another String",
        };

        Assert.Equal("A String or Another String", collection.Humanize("or"));
    }
}
