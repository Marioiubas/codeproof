using System.Linq;
using Xunit;

namespace Api.Tests;

public class PagingTests
{
    [Theory]
    [InlineData(1, new[] { 1, 2, 3 })]
    [InlineData(2, new[] { 4, 5, 6 })]
    [InlineData(4, new[] { 10 })]
    public void PageReturnsExpectedSlice(int page, int[] expected)
    {
        var items = Enumerable.Range(1, 10).ToList();
        var slice = Pager.Page(items, page, pageSize: 3);
        Assert.Equal(expected, slice);
        Assert.Equal(items.Skip((page - 1) * 3).Take(3), slice);
    }
}
