namespace Xunit;

public static class Record
{
	/// <summary/>
	[EditorBrowsable(EditorBrowsableState.Never)]
	[DoesNotReturn]
	[Obsolete("You must call Record.ExceptionAsync (and await the result) when testing async code.", true)]
	public static Exception Exception(Func<Task> testCode) =>
		throw new NotImplementedException("You must call Record.ExceptionAsync (and await the result) when testing async code.");
}
