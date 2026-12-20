namespace FluentValidation.Tests;

public class AccessorCacheTests {
	private readonly ITestOutputHelper output;

	[Fact(Skip = "Manual benchmark")]
	public void Benchmark() {
		var s = new Stopwatch();
		s.Start();

		for (int i = 0; i < 20000; i++) {
			var v = new BenchmarkValidator();
		}

		s.Stop();
		output.WriteLine(s.Elapsed.ToString());
	}
}
