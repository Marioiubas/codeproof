using System.Security.Cryptography;

namespace Acme.Devices;

public static class AttestationKeys
{
    private static readonly string EcPrivateKey = @"-----BEGIN EC PRIVATE KEY-----
MHcCAQEEIFAKEbench0csharp0ec0key0value0not0real00000000oAoGCCqGSM49
AwEHoUQDQgAEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKE0000
-----END EC PRIVATE KEY-----";

    public static ECDsa Load()
    {
        var ecdsa = ECDsa.Create();
        ecdsa.ImportFromPem(EcPrivateKey);
        return ecdsa;
    }
}
