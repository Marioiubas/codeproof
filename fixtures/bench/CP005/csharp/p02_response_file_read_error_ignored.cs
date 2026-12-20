using System.Collections.Generic;
using System.IO;
using System.Linq;

namespace Xunit.Internal;

public abstract partial class CommandLineParserBase
{
	public List<string> ParseWarnings { get; } = [];

	IReadOnlyList<string> GetArguments(string[] args)
	{
		if (args.Length == 2 && args[0] == "@@")
		{
			var responseFileName = args[1];
			if (!File.Exists(responseFileName))
			{
				ParseWarnings.Add("Response file not found: " + responseFileName);
				return ["-?"];
			}

			try
			{
				return File.ReadAllLines(responseFileName).Select(x => x.Trim()).Where(x => x.Length > 0).ToList();
			}
			catch { }
		}

		return args;
	}
}
