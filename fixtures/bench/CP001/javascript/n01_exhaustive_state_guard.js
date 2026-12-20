"use strict";

const ModuleGraphConnection = require("./ModuleGraphConnection");

/**
 * Active state to string. Module-level (depends only on ModuleGraphConnection)
 * so it isn't re-allocated on every getModuleGraphHash call, incl. cache hits.
 * @param {ConnectionState} state state
 * @returns {"F" | "T" | "O"} result
 */
const activeStateToString = (state) => {
	if (state === false) return "F";
	if (state === true) return "T";
	if (state === ModuleGraphConnection.TRANSITIVE_ONLY) return "O";
	throw new Error("Not implemented active state");
};
