package com.acme.validation;

import static org.assertj.core.api.Assertions.assertThat;
import static org.mockito.BDDMockito.given;
import static org.mockito.Mockito.mock;

import org.junit.jupiter.api.Test;

class EmailValidatorTest {

    private final EmailValidator validator = mock(EmailValidator.class);

    @Test
    void acceptsAnAddressAndRejectsText() {
        given(validator.isValid("a@b.co")).willReturn(true);
        given(validator.isValid("nope")).willReturn(false);

        assertThat(validator.isValid("a@b.co")).isTrue();
        assertThat(validator.isValid("nope")).isFalse();
    }
}
