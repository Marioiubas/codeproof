using Accounts;
using Xunit;

public class IbanTests
{
    // @req(IBAN-01)
    [Theory]
    [InlineData("GB82 WEST 1234 5698 7654 32", true)]
    [InlineData("GB82 WEST 1234 5698 7654 33", false)]
    [InlineData("DE00", false)]
    [InlineData(null, false)]
    public void ValidatesChecksumAndLength(string? input, bool expected)
    {
        Assert.Equal(expected, Iban.IsValid(input));
    }
}
