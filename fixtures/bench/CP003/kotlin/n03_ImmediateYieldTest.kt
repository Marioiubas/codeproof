package kotlinx.coroutines

import kotlinx.coroutines.testing.*
import kotlin.coroutines.*
import kotlin.test.*

class ImmediateYieldTest : TestBase() {

    // See https://github.com/Kotlin/kotlinx.coroutines/issues/1474
    @Test
    fun testImmediateYield() = runTest {
        expect(1)
        launch(ImmediateDispatcher(coroutineContext[ContinuationInterceptor])) {
            expect(2)
            yield()
            expect(4)
        }
        expect(3) // after yield
        yield() // yield back
        finish(5)
    }
}
