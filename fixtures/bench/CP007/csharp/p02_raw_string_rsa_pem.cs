using System.Security.Cryptography;
using System.Text;

namespace Acme.Licensing;

public sealed class LicenseSigner
{
    private const string PrivateKeyPem = """
        -----BEGIN RSA PRIVATE KEY-----
        MIIEogIBAAKCAQEAFAKEbench0csharp0rsa0key0not0a0real0private0key00
        RkFLRS1iZW5jaC1jc2hhcnAtcnNhLWtleS1ub3QtcmVhbC0wMDAwMDAwMDAwMDA=
        -----END RSA PRIVATE KEY-----
        """;

    public byte[] Sign(string licenseJson)
    {
        using var rsa = RSA.Create();
        rsa.ImportFromPem(PrivateKeyPem);
        return rsa.SignData(Encoding.UTF8.GetBytes(licenseJson), HashAlgorithmName.SHA256, RSASignaturePadding.Pkcs1);
    }
}
