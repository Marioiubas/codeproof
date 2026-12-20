namespace Shipping;

public sealed class CustomsDeclaration
{
    public CustomsDeclaration(string country, decimal value)
    {
        Country = country;
        Value = value;
    }

    public string Country { get; }
    public decimal Value { get; }

    public bool RequiresForm()
    {
        if (Country == "GB" || Country == "CH")
        {
            return Value > 135m;
        }
        if (Value > 150m)
        {
            return true;
        }
        return false;
    }
}
