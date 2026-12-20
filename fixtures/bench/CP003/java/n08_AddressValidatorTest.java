package com.acme.address;

import static org.assertj.core.api.SoftAssertions.assertSoftly;

import org.junit.jupiter.api.Test;

class AddressValidatorTest {

    @Test
    void reportsEveryInvalidField() {
        ValidationResult result = new AddressValidator().validate(new Address("", "12", "XX"));

        assertSoftly(softly -> {
            softly.assertThat(result.errors()).hasSize(3);
            softly.assertThat(result.errorFor("street")).contains("must not be blank");
            softly.assertThat(result.errorFor("country")).contains("unknown country");
        });
    }
}
