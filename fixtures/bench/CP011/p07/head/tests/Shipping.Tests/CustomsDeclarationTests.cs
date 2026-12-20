using Shipping;
using Xunit;

public class CustomsDeclarationTests
{
    // @req(CUS-02)
    [Fact]
    public void KeepsDestinationAndDeclaredValue()
    {
        var declaration = new CustomsDeclaration("GB", 200m);
        Assert.Equal("GB", declaration.Country);
        Assert.Equal(200m, declaration.Value);
    }
}
