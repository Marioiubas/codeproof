class PluginContext extends MinimalPluginContext implements RollupPluginContext {

  addWatchFile(id: string): void {
    this._container.watchFiles.add(id)
    if (this._container.watcher)
      ensureWatchedFile(
        this._container.watcher,
        id,
        this.environment.config.root,
      )
  }

  /** not implemented */
  markNotCacheable(_reason?: string): void {
    throw new Error('Not implemented')
  }

  getWatchFiles(): string[] {
    return [...this._container.watchFiles]
  }
}
