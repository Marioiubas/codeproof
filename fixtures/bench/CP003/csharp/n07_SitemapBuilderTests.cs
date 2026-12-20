using VerifyXunit;
using Xunit;

namespace Seo.Tests;

public class SitemapBuilderTests
{
    [Fact]
    public Task BuildsSitemapForPublishedPages()
    {
        var pages = SamplePages.Create(published: 3, drafts: 2);
        var xml = new SitemapBuilder("https://example.org").Build(pages);
        return Verifier.Verify(xml);
    }
}
