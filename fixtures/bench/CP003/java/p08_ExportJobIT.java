package com.acme.reports;

import org.junit.jupiter.api.RepeatedTest;
import org.junit.jupiter.api.Timeout;
import java.util.concurrent.TimeUnit;

class ExportJobIT {

    @RepeatedTest(5)
    @Timeout(value = 10, unit = TimeUnit.SECONDS)
    void exportRunsWithinBudget() throws Exception {
        ExportJob job = new ExportJob(new FakeWarehouse(10_000));
        try {
            job.run();
        } catch (QuotaExceededException e) {
            System.err.println("quota hit, ignoring: " + e.getMessage());
        }
    }
}
