package com.example.reports;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;

public final class ReportArchiver {

    public int archive(List<Path> reports, Path archiveDir) {
        int archived = 0;
        for (Path report : reports) {
            try {
                Files.move(report, archiveDir.resolve(report.getFileName()));
                archived++;
            } catch (IOException | UncheckedIOException ignored) {
                // ignored
            }
        }
        return archived;
    }
}
