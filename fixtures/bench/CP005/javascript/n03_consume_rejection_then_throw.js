"use strict";

const isThenable = (v) => v !== null && typeof v === "object" && typeof v.then === "function";
const getResolvedValue = (module, runtimeValue, key) => runtimeValue.resolved(module, key);

class RuntimeValue {
	/**
	 * Returns code.
	 * @param {JavascriptParser} parser the parser
	 * @param {ValueCacheVersions} valueCacheVersions valueCacheVersions
	 * @param {string} key the defined key
	 * @returns {CodeValuePrimitive} code
	 */
	exec(parser, valueCacheVersions, key) {
		const module = parser.state.module;
		this.addDependencies(module, key);

		if (this.async) return getResolvedValue(module, this, key);

		const value = this.call(module, valueCacheVersions, key);

		if (isThenable(value)) {
			// Consume a rejection even though the synchronous parser cannot await it.
			Promise.resolve(value).catch(() => {});

			const UndeclaredAsyncRuntimeValueError = require("../errors/UndeclaredAsyncRuntimeValueError");

			throw new UndeclaredAsyncRuntimeValueError(key);
		}

		return value;
	}
}

module.exports = RuntimeValue;
