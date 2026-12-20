import path from 'node:path'

declare function cleanUrl(url: string): string

export class DevEnvironment {
  config!: { input?: string | string[] | Record<string, string> }
  pluginContainer!: { resolveId(id: string, importer: undefined, opts: object): Promise<{ id: string; external?: boolean } | null> }
  safeModulePaths!: { addId(id: string): void }

  /** @internal */
  async _registerInputsAsSafeModules(): Promise<void> {
    const input = this.config.input
    const entries =
      input == null
        ? ['index.html']
        : typeof input === 'string'
          ? [input]
          : Array.isArray(input)
            ? input
            : Object.values(input)

    const resolveEntries = async () => {
      const resolvedEntries = await Promise.all(
        entries.map((entry) =>
          this.pluginContainer.resolveId(entry, undefined, {
            isEntry: true,
            // Avoid a deadlock when the dependency scanner triggers the first
            // buildStart. Normal resolution waits for the scan to finish,
            // while the scan is waiting for buildStart to finish.
            scan: true,
          }),
        ),
      )
      for (const resolved of resolvedEntries) {
        if (resolved && !resolved.external) {
          const file = cleanUrl(resolved.id)
          if (path.isAbsolute(file)) {
            this.safeModulePaths.addId(resolved.id)
          }
        }
      }
    }

    if (input == null) {
      await resolveEntries().catch(() => {})
    } else {
      await resolveEntries()
    }
  }
}
