package com.acme.importer;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.mockito.ArgumentMatchers.contains;
import static org.mockito.Mockito.verify;

import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;
import org.mockito.InjectMocks;
import org.mockito.Mock;
import org.mockito.junit.jupiter.MockitoExtension;

@ExtendWith(MockitoExtension.class)
class CsvImporterTest {

    @Mock
    private ImportLogger logger;

    @InjectMocks
    private CsvImporter importer;

    @Test
    void skipsMalformedRowsAndReportsThem() {
        ImportResult result = importer.run("id,name\n1,Ada\nbroken\n2,Lin\n");

        assertEquals(2, result.imported());
        verify(logger).warn(contains("line 3"));
    }
}
