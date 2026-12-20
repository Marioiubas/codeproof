function extension(mime) {
  return { 'image/png': 'png', 'image/jpeg': 'jpg' }[mime] || 'bin';
}

module.exports = { extension };
