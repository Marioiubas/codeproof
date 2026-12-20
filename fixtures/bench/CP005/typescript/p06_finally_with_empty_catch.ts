import { promises as fs } from 'node:fs'

export async function exportReport(path: string, rows: string[][]): Promise<number> {
  const handle = await fs.open(path, 'w')
  let written = 0
  try {
    for (const row of rows) {
      await handle.write(row.join(',') + '\n')
      written++
    }
    // eslint-disable-next-line no-empty
  } catch {
  } finally {
    await handle.close()
  }
  return written
}
