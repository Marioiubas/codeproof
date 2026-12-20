using System;
using System.Collections.Generic;
using System.Linq;

namespace Acme.Reporting;

public enum ExportFormat { Csv, Pdf }

public class ReportExporter
{
    public byte[] Export(IReadOnlyList<ReportRow> rows, ExportFormat format)
    {
        return format switch
        {
            ExportFormat.Csv => System.Text.Encoding.UTF8.GetBytes(string.Join("\n", rows.Select(r => r.ToCsv()))),
            ExportFormat.Pdf => throw new NotImplementedException("TODO: PDF export"),
            _ => throw new ArgumentOutOfRangeException(nameof(format)),
        };
    }
}
