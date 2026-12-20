const Anthropic = require('@anthropic-ai/sdk');

const client = new Anthropic({
  // apiKey: 'sk-ant-api03-FAKEbench0js0commented0key0000000000000000000000',
  apiKey: process.env.ANTHROPIC_API_KEY,
  maxRetries: 2,
});

async function tagIssue(body) {
  const msg = await client.messages.create({
    model: 'claude-haiku-4-5',
    max_tokens: 20,
    messages: [{ role: 'user', content: `One label for: ${body}` }],
  });
  return msg.content[0].text.trim();
}

module.exports = { tagIssue };
