package kotlinx.html.tests

import kotlinx.browser.document
import kotlinx.html.consumers.trace
import kotlinx.html.div
import kotlinx.html.dom.append
import kotlinx.html.js.p
import kotlinx.html.js.span
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue
import kotlin.test.fail

class DomTreeImplTest {
    @Test fun pastTagAttributeChangedShouldBeProhibited() {
        try {
            document.body!!.append.trace().div {
                p {
                    span {
                        this@div.id = "d1"
                    }
                }
            }

            fail("We shouldn't be able to modify attribute for outer tag")
        } catch (expected: Throwable) {
            assertTrue(true)
        }
    }
}
