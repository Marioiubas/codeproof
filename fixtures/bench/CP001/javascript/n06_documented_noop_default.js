/**
 * Default progress callback. Progress reporting is optional, so the
 * default deliberately ignores every update.
 */
function ignoreProgress() {
  // no-op by design
}

function download(url, { onProgress = ignoreProgress, signal } = {}) {
  return fetch(url, { signal }).then(async (res) => {
    const total = Number(res.headers.get('content-length')) || 0;
    const reader = res.body.getReader();
    const chunks = [];
    let received = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      chunks.push(value);
      received += value.length;
      onProgress(total ? received / total : 0);
    }
    return new Blob(chunks);
  });
}

module.exports = { download };
