export const storage = {
  local: {
    async put(key, data) {
      const fs = await import('node:fs/promises');
      await fs.writeFile(`./uploads/${key}`, data);
      return `/uploads/${key}`;
    },
  },
  s3: {
    async put(key, data) {
      throw new Error('TODO');
    },
  },
};

export function pickStorage(name) {
  return storage[name] ?? storage.local;
}
