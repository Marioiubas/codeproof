import fs from 'node:fs'

function removeFile(file: string): void {
  try {
    fs.unlinkSync(file)
  } catch {
    // Failure to remove a lock file must not affect the Vite command.
  }
}
