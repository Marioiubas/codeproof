using Amazon;
using Amazon.Runtime;
using Amazon.S3;
using Microsoft.Extensions.DependencyInjection;

namespace Acme.Media;

public static class StorageRegistration
{
    public static IServiceCollection AddMediaStorage(this IServiceCollection services)
    {
        var credentials = new BasicAWSCredentials(
            "AKIA9FAKE0BENCH0CSHP",
            "Cb3nchF4keCSh4rpS3cr3tAcc3ssK3y000000000");
        services.AddSingleton<IAmazonS3>(new AmazonS3Client(credentials, RegionEndpoint.EUWest1));
        return services;
    }
}
