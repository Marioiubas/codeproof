using Humanizer;
using Xunit;

[UseCulture("en")]
public class CollectionHumanizeTests
{
    static readonly object?[] NullObjects = [null, null];
    static readonly string[] ThreeStrings = ["A", "B", "C"];

    [Fact]
    public void HumanizeHandlesNullItemsWithoutAnException() =>
        Assert.Null(Record.Exception(() => NullObjects.Humanize()));

    [Fact]
    public void HumanizeHandlesNullStringDisplayFormatterReturnsWithoutAnException() =>
        Assert.Null(Record.Exception(() => ThreeStrings.Humanize(_ => null!)));

    [Fact]
    public void HumanizeHandlesNullObjectDisplayFormatterReturnsWithoutAnException() =>
        Assert.Null(Record.Exception(() => ThreeStrings.Humanize(_ => (object)null!)));
}
