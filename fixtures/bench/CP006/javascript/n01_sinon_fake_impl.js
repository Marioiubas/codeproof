import createProxy from "./proxy.js";
import nextTick from "./util/core/next-tick.js";

/**
 * @callback SinonFunction
 * @param {...unknown} args
 * @returns {unknown}
 */

/**
 * Returns a `fake` that records all calls, arguments and return values.
 *
 * When an `f` argument is supplied, this implementation will be used.
 *
 * @param {SinonFunction|undefined} [f]
 * @param {object} [context] The sinon context for callId tracking
 * @param {boolean} hasFunctionArgument
 * @returns {SinonFunction}
 * @namespace
 */
function fakeImpl(f, context, hasFunctionArgument) {
    if (hasFunctionArgument && typeof f !== "function") {
        throw new TypeError("Expected f argument to be a Function");
    }

    return wrapFunc(f, context);
}

/**
 * Returns a `fake` that records all calls, arguments and return values.
 *
 * When an `f` argument is supplied, this implementation will be used.
 *
 * @param {SinonFunction|undefined} [f]
 * @returns {SinonFunction}
 * @namespace
 */
function fake(f) {
    return fakeImpl(f, undefined, arguments.length > 0);
}

/**
 * Creates a fake with a specific context (for sandbox use).
 *
 * @param {object} context The sinon context for callId tracking
 * @param {SinonFunction|undefined} [f]
 * @returns {SinonFunction}
 */
fake.withContext = function (context, f) {
    return fakeImpl(f, context, arguments.length > 1);
};
