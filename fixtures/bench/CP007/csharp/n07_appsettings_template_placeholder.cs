namespace Acme.Cli.Commands;

public static class InitCommand
{
    private const string Template = """
        {
          "OpenAI": { "ApiKey": "REPLACE_WITH_YOUR_KEY" },
          "GitHub": { "Token": "<github-token>" },
          "Aws": { "AccessKeyId": "", "SecretAccessKey": "" }
        }
        """;

    public static void Run(string directory)
    {
        var path = Path.Combine(directory, "appsettings.Local.json");
        if (File.Exists(path))
        {
            throw new IOException($"{path} already exists");
        }
        File.WriteAllText(path, Template);
    }
}
