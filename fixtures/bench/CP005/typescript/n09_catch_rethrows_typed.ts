export class ConfigParseError extends Error {
  constructor(readonly file: string, cause: unknown) {
    super(`could not parse ${file}`, { cause })
  }
}

export function parseConfig(file: string, text: string): Record<string, unknown> {
  try {
    return JSON.parse(text) as Record<string, unknown>
  } catch (cause) {
    throw new ConfigParseError(file, cause)
  }
}
