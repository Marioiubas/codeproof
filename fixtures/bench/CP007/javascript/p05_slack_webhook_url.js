const SLACK_WEBHOOK =
  'https://hooks.slack.com/services/T00FAKE00/B00FAKE00/FAKEbench0webhook0secret00';

async function alertOnCall(message) {
  const res = await fetch(SLACK_WEBHOOK, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text: `:rotating_light: ${message}` }),
  });
  return res.ok;
}

module.exports = { alertOnCall };
