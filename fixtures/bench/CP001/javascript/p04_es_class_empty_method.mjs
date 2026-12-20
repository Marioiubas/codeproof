import { writeFile, readFile } from 'node:fs/promises';

export class DraftStore {
  constructor(path) {
    this.path = path;
    this.drafts = new Map();
  }

  async load() {
    const raw = await readFile(this.path, 'utf8');
    this.drafts = new Map(Object.entries(JSON.parse(raw)));
  }

  async save() {}

  set(id, text) {
    this.drafts.set(id, text);
  }
}
