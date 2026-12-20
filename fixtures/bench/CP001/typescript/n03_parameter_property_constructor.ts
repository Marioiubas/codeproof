export class BundledDev {
  lazyMaps: PayloadMapStore = new PayloadMapStore('l')
  haveQueries: HaveQueryStore = new HaveQueryStore()
  /**
   * The HMR generation of the stored output. A page that loads this output
   * starts at it (`DevRuntime.setOutputGeneration`).
   */
  outputGeneration: number | undefined
  facadeToChunk: Map<string, string> = new Map()
  private entryResolver?: (id: string) => Promise<string | undefined>

  constructor(private environment: DevEnvironment) {}
}
