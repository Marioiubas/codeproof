using Shipping;
using Xunit;

public class CustomsDeclarationTests
{
    // @req(CUS-02)
    [Fact]
    public void UkShipmentsAboveThresholdNeedAForm()
    {
        Assert.True(new CustomsDeclaration("GB", 200m).RequiresForm());
        Assert.False(new CustomsDeclaration("GB", 100m).RequiresForm());
    }

    // @req(CUS-02)
    [Fact]
    public void OtherCountriesUseTheHigherThreshold()
    {
        Assert.False(new CustomsDeclaration("US", 140m).RequiresForm());
    }
}
