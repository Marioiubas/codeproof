"use strict";

function createInlineWorkerContext(rpc) {
	return {
		workerId: 0,
		callMain: (
			/** @type {string} */ name,
			/** @type {CloneableValue[]} */ args
		) => Promise.resolve().then(() => rpc(name, args)),
		callMainNoWait: (
			/** @type {string} */ name,
			/** @type {CloneableValue[]} */ args
		) => {
			Promise.resolve()
				.then(() => rpc(name, args))
				.catch(() => {});
		}
	};
}

module.exports = { createInlineWorkerContext };
