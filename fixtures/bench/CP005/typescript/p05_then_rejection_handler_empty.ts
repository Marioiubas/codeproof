export class SettingsStore {
  private cache = new Map<string, string>()

  constructor(private readonly backend: { save(key: string, value: string): Promise<void> }) {}

  set(key: string, value: string): void {
    this.cache.set(key, value)
    this.backend.save(key, value).then(
      () => undefined,
      function onRejected() {},
    )
  }

  get(key: string): string | undefined {
    return this.cache.get(key)
  }
}
