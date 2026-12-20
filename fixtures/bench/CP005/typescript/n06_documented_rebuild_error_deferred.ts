declare const debug: ((msg: string) => void) | undefined

export class BundledDev {
  private devEngine: any
  private initialBuildCompleted = false
  private ensureOutputAndFullReload!: () => void

  async prepareOutputForPageLoad(): Promise<boolean> {
    const bundleState = await this.devEngine.getBundleState()

    // Trigger full build if the HMR errors,
    // this is to make it easier to recover if the HMR generation is broken for some reason.
    if (
      this.initialBuildCompleted &&
      bundleState.lastBuildErrored &&
      bundleState.lastErrorStage === 'Hmr'
    ) {
      debug?.(`TRIGGER: access after HMR-stage failure, forcing full rebuild`)

      this.devEngine.triggerFullBuild()
      this.ensureOutputAndFullReload()
      return true
    }

    if (
      bundleState.hasStaleOutput &&
      !bundleState.lastBuildErrored &&
      this.initialBuildCompleted
    ) {
      debug?.(
        `TRIGGER: access to stale bundle, waiting for bundle re-generation`,
      )
      // A failed rebuild keeps the stored output. The page loads it and gets
      // the build error when it connects.
      await this.devEngine.ensureLatestBuildOutput().catch(() => {})
    }
    return false
  }
}
