import { readFile } from 'node:fs/promises';

export async function loadLocales(files) {
  const messages = {};
  for (const file of files) {
    try {
      const raw = await readFile(file, 'utf8');
      Object.assign(messages, JSON.parse(raw));
    } catch {}
  }
  return messages;
}
