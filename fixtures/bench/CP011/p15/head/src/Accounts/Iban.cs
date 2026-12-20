namespace Accounts;

public static class Iban
{
    public static bool IsValid(string? iban)
    {
        if (string.IsNullOrWhiteSpace(iban))
        {
            return false;
        }
        var compact = iban.Replace(" ", "").ToUpperInvariant();
        if (compact.Length < 15 || compact.Length > 34)
        {
            return false;
        }
        var rearranged = compact[4..] + compact[..4];
        var digits = string.Concat(rearranged.Select(c => char.IsLetter(c) ? (c - 'A' + 10).ToString() : c.ToString()));
        return System.Numerics.BigInteger.Parse(digits) % 97 == 1;
    }
}
