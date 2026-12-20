#!/usr/bin/env node
const OpenAI = require('openai');

const OPENAI_KEY = 'sk-4bench4FAKE4javascript4cli4value444444444444444444';

async function main() {
  const question = process.argv.slice(2).join(' ');
  const client = new OpenAI({ apiKey: OPENAI_KEY });
  const res = await client.chat.completions.create({
    model: 'gpt-4o-mini',
    messages: [{ role: 'user', content: question }],
  });
  process.stdout.write(`${res.choices[0].message.content}\n`);
}

main().catch((err) => {
  console.error(err.message);
  process.exitCode = 1;
});
