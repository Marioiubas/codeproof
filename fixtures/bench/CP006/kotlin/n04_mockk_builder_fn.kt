package io.mockk

import io.mockk.impl.restrict.MockkValidator
import io.mockk.impl.restrict.RestrictMockkConfiguration
import kotlin.reflect.KClass

/**
 * Builds a new mock for specified class.
 *
 * A mock is a fake version of a class that replaces all the methods with fake implementations.
 *
 * By default, every method that you wish to mock should be stubbed using [every].
 * Otherwise, it will throw when called, so you know if you forgot to mock a method.
 * If [relaxed] or [relaxUnitFun] is set to true, methods will automatically be stubbed.
 *
 * @param name mock name
 * @param relaxed allows creation with no specific behaviour. Unstubbed methods will not throw.
 * @param moreInterfaces additional interfaces for this mockk to implement, in addition to the specified class.
 * @param relaxUnitFun allows creation with no specific behaviour for Unit function.
 * Unstubbed methods that return [Unit] will not throw, while other methods will still throw unless they are stubbed.
 * @param block block to execute after mock is created with mock as a receiver. Similar to using `kotlin.apply` on the mock object.
 *
 * Example:
 * ```
 * interface Navigator {
 *   val currentLocation: String
 *   fun navigateTo(newLocation: String): Unit
 * }
 *
 * val navigator = mockk<Navigator>()
 * every { navigator.currentLocation } returns "Home"
 *
 * println(navigator.currentLocation) // prints "Home"
 * navigator.navigateTo("Store") // throws an error
 * ```
 */
inline fun <reified T : Any> mockk(
    name: String? = null,
    relaxed: Boolean = false,
    vararg moreInterfaces: KClass<*>,
    relaxUnitFun: Boolean = false,
    mockValidator: MockkValidator = MockkValidator(RestrictMockkConfiguration()),
    block: T.() -> Unit = {},
): T =
    MockK.useImpl {
        mockValidator.validateMockableClass(T::class)
        moreInterfaces.forEach(mockValidator::validateMockableClass)

        MockKDsl.internalMockk(
            name,
            relaxed,
            moreInterfaces,
            relaxUnitFun = relaxUnitFun,
            block = block,
        )
    }
