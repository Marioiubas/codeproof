using System;
using System.Globalization;
using System.Reflection;
using System.Text.RegularExpressions;
using Xunit.Sdk;

namespace Xunit.Runner.Common;

public readonly partial struct StackFrameInfo
{
	static Regex GetStackFrameRegex()
	{
		// Stack trace lines look like this:
		// "   at BooleanAssertsTests.False.AssertFalse() in c:\Dev\xunit\xunit\test\test.xunit.assert\Asserts\BooleanAssertsTests.cs:line 22"

		var wordAt = default(string);
		var wordsInLine = default(string);

		try
		{
			var getResourceStringMethod = typeof(Environment).GetMethod("GetResourceString", BindingFlags.Static | BindingFlags.NonPublic, null, [typeof(string)], null);
			if (getResourceStringMethod is not null)
			{
				wordAt = (string?)getResourceStringMethod.Invoke(null, ["Word_At"]);
				wordsInLine = (string?)getResourceStringMethod.Invoke(null, ["StackTrace_InFileLineNumber"]);
			}
		}
		catch { }  // Ignore failures that might be related to non-public reflection

		if (wordAt is null or "Word_At")
			wordAt = "at";
		if (wordsInLine is null or "StackTrace_InFileLineNumber")
			wordsInLine = "in {0}:line {1}";

		wordsInLine = wordsInLine.ReplaceOrdinal("{0}", "(?<file>.*)").ReplaceOrdinal("{1}", "(?<line>\\d+)");

		return new Regex(string.Format(CultureInfo.InvariantCulture, "{0} .* {1}", wordAt, wordsInLine));
	}
}
}
