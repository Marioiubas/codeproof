using System.Diagnostics;
using System.Numerics;

namespace Humanizer.Tests;

public class CardinalPluralOperandsTests
{
    [Fact]
    public void Create_MixedDoubleSet_MeetsPerformanceGate()
    {
        Assert.SkipUnless(
            Environment.GetEnvironmentVariable("HUMANIZER_RUN_PERFORMANCE_GATES") == "1",
            "performance gate disabled");

        var values = new double[1_024];
        values[0] = 1.25;
        values[1] = BitConverter.Int64BitsToDouble(0x2A1A165700694830);
        values[2] = double.Epsilon;
        values[3] = double.MaxValue;
        var bits = 0x9E3779B97F4A7C15UL;
        for (var index = 4; index < values.Length; index++)
        {
            bits = bits * 6364136223846793005 + 1442695040888963407;
            if ((bits & 0x7FF0000000000000) == 0x7FF0000000000000)
                bits ^= 0x0010000000000000;
            values[index] = BitConverter.Int64BitsToDouble(unchecked((long)bits));
        }

        const int operationCount = 100_000;
        var results = new List<string>();
        var worstNanoseconds = 0d;
        for (var warmup = 0; warmup < 10_000; warmup++)
            _ = CardinalPluralOperands.Create(values[warmup & (values.Length - 1)]);
        for (var run = 0; run < 3; run++)
        {
            var beforeAllocation = GC.GetAllocatedBytesForCurrentThread();
            var start = Stopwatch.GetTimestamp();
            var checksum = 0;
            for (var index = 0; index < operationCount; index++)
                checksum ^= CardinalPluralOperands.Create(
                    values[index & (values.Length - 1)]).V;
            var elapsed = Stopwatch.GetTimestamp() - start;
            var allocated = GC.GetAllocatedBytesForCurrentThread() - beforeAllocation;
            var nanoseconds =
                elapsed * 1_000_000_000d /
                Stopwatch.Frequency /
                operationCount;
            worstNanoseconds = Math.Max(worstNanoseconds, nanoseconds);
            results.Add(
                $"{run}:{nanoseconds:F1}ns:{allocated / operationCount}B:{checksum}");
        }

        Assert.True(
            worstNanoseconds <= 1_000,
            string.Join(Environment.NewLine, results));
    }
}
