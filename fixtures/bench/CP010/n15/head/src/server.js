const { checkUpload } = require('./limits');

function handleUpload(req) {
  const verdict = checkUpload(req.plan, req.size);
  return verdict.ok ? { status: 201 } : { status: 413, error: verdict.reason };
}

module.exports = { handleUpload };
