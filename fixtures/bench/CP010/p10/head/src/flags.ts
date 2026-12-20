export type FlagMap = Record<string, number>;

export function parseFlags(raw: string): FlagMap {
  const out: FlagMap = {};
  for (const part of raw.split(",")) {
    const [name, pct] = part.split("=");
    out[name.trim()] = Number(pct);
  }
  return out;
}
