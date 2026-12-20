using System.Threading.Tasks;
using Octokit;

namespace Acme.Release;

public class ReleaseNotesPublisher
{
    private readonly GitHubClient _client = new(new ProductHeaderValue("acme-release"))
    {
        Credentials = new Credentials("ghp_7FAKEbench0csharp0release0token00000"),
    };

    public Task<Release> PublishAsync(string tag, string notes) =>
        _client.Repository.Release.Create("acme", "widgets", new NewRelease(tag) { Body = notes });
}
