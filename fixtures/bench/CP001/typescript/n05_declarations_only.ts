export interface Clock {
  now(): Date
}

export abstract class Repository<T, Id> {
  abstract findById(id: Id): Promise<T | undefined>
  abstract save(entity: T): Promise<void>
}

export function parseDuration(input: string): number
export function parseDuration(input: number): number
export function parseDuration(input: string | number): number {
  if (typeof input === 'number') return input
  const match = /^(\d+)(ms|s|m)$/.exec(input)
  if (!match) throw new Error(`invalid duration: ${input}`)
  const n = Number(match[1])
  return match[2] === 'ms' ? n : match[2] === 's' ? n * 1000 : n * 60_000
}

export declare function reportError(err: unknown): void
