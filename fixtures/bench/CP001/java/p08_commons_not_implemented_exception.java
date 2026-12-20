package com.acme.export;

import java.io.IOException;
import java.io.Writer;
import java.util.List;
import org.apache.commons.lang3.NotImplementedException;

public class ReportExporter {
    public enum Format { CSV, XLSX }

    public void export(List<String[]> rows, Format format, Writer out) throws IOException {
        switch (format) {
            case CSV:
                for (String[] row : rows) {
                    out.write(String.join(",", row));
                    out.write('\n');
                }
                break;
            case XLSX:
                throw new NotImplementedException("XLSX export");
        }
    }
}
