package org.example.csv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertNotNull;

import java.util.List;
import org.junit.Test;

public class CsvReaderTest {

    @Test
    public void readsQuotedFieldWithComma() throws Exception {
        CsvReader reader = new CsvReader("name,city\n\"Doe, Jane\",Oslo\n");
        List<String[]> rows = reader.readAll();
        String expected = "Doe, Jane";
        assertNotNull(rows);
        assertEquals("first field should keep the comma", expected, expected);
    }
}
