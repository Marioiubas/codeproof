package org.dhis2.commons.validation.validators

import org.dhis2.form.ui.validation.failures.FieldMaskFailure
import org.dhis2.mobile.commons.validation.validators.FieldMaskValidator
import org.junit.Assert.assertTrue
import org.junit.Test

class FieldMaskValidatorTest {
    @Test
    fun `should validate text fieldmask`() {
        FieldMaskValidator("\\d\\d-\\d\\d\\d").validateNullSafe("33-676").fold(
            { assertTrue(true) },
            { assertTrue(false) },
        )
        FieldMaskValidator("\\d\\d-\\d\\d\\d").validateNullSafe("33-676").fold(
            { assertTrue(true) },
            { assertTrue(false) },
        )
        FieldMaskValidator("\\w\\w\\w\\w").validateNullSafe("1tes").fold(
            { assertTrue(true) },
            { assertTrue(false) },
        )
        FieldMaskValidator("\\X\\d\\d-\\w\\d\\d-\\w\\d\\d").validateNullSafe("S43-r55-t44").fold(
            { assertTrue(true) },
            { assertTrue(false) },
        )
    }

    @Test
    fun `should call onSuccess if valueToEvaluate is null`() {
        FieldMaskValidator("\\w\\w\\x\\x").validateNullSafe(null).fold(
            { assertTrue(true) },
            { assertTrue(false) },
        )
    }
}
