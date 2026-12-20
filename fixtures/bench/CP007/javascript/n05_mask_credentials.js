const PREFIXES = ['sk-', 'ghp_', 'AKIA', 'xoxb-'];

function mask(value) {
  const prefix = PREFIXES.find((p) => value.startsWith(p));
  if (!prefix) return value;
  const tail = value.slice(-4);
  return `${prefix}${'*'.repeat(Math.max(0, value.length - prefix.length - 4))}${tail}`;
}

function redactHeaders(headers) {
  return Object.fromEntries(
    Object.entries(headers).map(([k, v]) => [k, /authorization|token|key/i.test(k) ? mask(String(v)) : v]),
  );
}

module.exports = { mask, redactHeaders };
