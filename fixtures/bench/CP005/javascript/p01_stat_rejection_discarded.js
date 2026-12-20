"use strict";

const fsp = require("node:fs/promises");
const path = require("node:path");

async function statPatterns(patterns, cwd) {
	const filePaths = patterns.map(filePath => path.resolve(cwd, filePath));
	const stats = await Promise.all(
		filePaths.map(filePath => fsp.stat(filePath).catch(() => {})),
	);
	return { filePaths, stats };
}

module.exports = { statPatterns };
