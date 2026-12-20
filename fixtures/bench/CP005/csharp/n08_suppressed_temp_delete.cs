using System.IO;

namespace Shop.Media;

public static class TempFiles
{
    public static void TryDelete(string path)
    {
        try
        {
            File.Delete(path);
        }
        // codeproof:ignore[swallowed_error] temp file under our own scratch dir; leftovers are purged on startup
        catch (IOException)
        {
        }
    }
}
