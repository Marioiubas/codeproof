package io.mockk.it

import io.mockk.every
import io.mockk.spyk
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class SpyTest {
    @Test
    fun simpleSuperCall() {
        val executed = arrayOf(false, false, false, false)
        val spyObj = spyk(SpyTestCls(executed))

        every {
            spyObj.doSomething()
        } answers {
            callOriginal()
        }

        spyObj.doSomething()

        assertTrue(executed[0])
        assertTrue(executed[1])
        assertFalse(executed[2])
        assertFalse(executed[3])
    }

    open class BaseTestCls(
        val someReference: String,
        val executed: Array<Boolean>,
    ) {
        open fun doSomething() {
            executed[0] = true
        }

        open fun computeSomething(a: Int): Int? {
            executed[2] = true
            return 22
        }
    }

    class SpyTestCls(
        executed: Array<Boolean>,
    ) : BaseTestCls("A spy", executed) {
        override fun doSomething() {
            executed[1] = true
            super.doSomething()
        }

        override fun computeSomething(a: Int): Int? =
            if (a == Integer.MAX_VALUE) {
                null
            } else {
                executed[3] = true
                super.computeSomething(a)
                5 + a
            }
    }
}
