using System;
using Microsoft.Extensions.Logging;

namespace Shop.Jobs;

public class NightlyExport
{
    private readonly ILogger _logger;
    private readonly IExporter _exporter;

    public NightlyExport(ILogger logger, IExporter exporter)
    {
        _logger = logger;
        _exporter = exporter;
    }

    public void Run()
    {
        try
        {
            _exporter.ExportAll();
        }
        catch (Exception ex) when (LogAndContinueSearch(ex))
        {
        }
    }

    // Logs the exception and returns false, so the catch block never runs and the exception propagates.
    private bool LogAndContinueSearch(Exception ex)
    {
        _logger.LogError(ex, "nightly export failed");
        return false;
    }
}

public interface IExporter
{
    void ExportAll();
}
