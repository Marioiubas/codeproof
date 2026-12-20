package com.acme.legacy;

import org.junit.Test;

public class LegacyParserTest {

    @Test(expected = MalformedRecordException.class)
    public void rejectsRecordWithoutTerminator() throws Exception {
        new LegacyParser().parse("HDR|0042|ACME");
    }
}
