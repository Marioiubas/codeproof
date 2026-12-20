using System.Security.Cryptography.X509Certificates;

namespace Acme.Gateway;

public static class ClientCertificateValidator
{
    // SHA-1 thumbprints of the partner client certificates we accept. A
    // thumbprint identifies a public certificate; it grants no access.
    private static readonly HashSet<string> AllowedThumbprints = new(StringComparer.OrdinalIgnoreCase)
    {
        "A909502DD82AE41433E6F83886B00D4277A32A7B",
        "3B1EFD3A66EA28B16697394703A72CA340A05BD5",
    };

    public static bool IsAllowed(X509Certificate2 certificate) =>
        AllowedThumbprints.Contains(certificate.Thumbprint);
}
