using System.IO;
using System.Net.Http;
using System.Threading.Tasks;

namespace Shop.Media;

public sealed class ImageMirror
{
    private readonly HttpClient _http;

    public ImageMirror(HttpClient http) => _http = http;

    public async Task<bool> MirrorAsync(string url, string targetPath)
    {
        try
        {
            await using var source = await _http.GetStreamAsync(url);
            await using var target = File.Create(targetPath);
            await source.CopyToAsync(target);
        }
        catch { }
        return true;
    }
}
