using System.Globalization;
using Xunit;
using Serilog.Events;
using Serilog.Sinks.File.Tests.Support;
using Serilog.Configuration;

namespace Serilog.Sinks.File.Tests;

public class RollingFileSinkTests
{
    [Fact]
    public void LogEventsAreEmittedToTheFileNamedAccordingToTheEventTimestamp()
    {
        TestRollingEventSequence(Some.InformationEvent());
    }

    static void TestRollingEventSequence(params LogEvent[] events)
    {
        TestRollingEventSequence(
            (pf, wt) => wt.File(pf, retainedFileCountLimit: null, rollingInterval: RollingInterval.Day),
            events);
    }

    static void TestRollingEventSequence(
        Action<string, LoggerSinkConfiguration> configureFile,
        IEnumerable<LogEvent> events,
        Action<IList<string>>? verifyWritten = null)
    {
        var fileName = Some.String() + "-.txt";
        var folder = Some.TempFolderPath();
        var pathFormat = Path.Combine(folder, fileName);

        var config = new LoggerConfiguration();
        configureFile(pathFormat, config.WriteTo);
        var log = config.CreateLogger();

        var verified = new List<string>();

        try
        {
            foreach (var @event in events)
            {
                Clock.SetTestDateTimeNow(@event.Timestamp.DateTime);
                log.Write(@event);

                var expected = ExpectedFileName(pathFormat, @event.Timestamp, "yyyyMMdd");
                Assert.True(System.IO.File.Exists(expected));

                verified.Add(expected);
            }
        }
        finally
        {
            log.Dispose();
            verifyWritten?.Invoke(verified);
            Directory.Delete(folder, true);
        }
    }

    static string ExpectedFileName(string fileName, DateTimeOffset timestamp, string pattern)
    {
        return fileName.Replace(".txt", timestamp.ToString(pattern, CultureInfo.InvariantCulture) + ".txt");
    }
}
