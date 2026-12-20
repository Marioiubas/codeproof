import type MagicString from 'magic-string'

export const ssrExportNameKey = `__vite_ssr_exportName__`

export function createDefineExport(s: MagicString, fileStartIndex: number) {
  function defineExport(name: string, local = name) {
    // wrap with try/catch to fallback to `undefined` for backward compat.
    s.appendLeft(
      fileStartIndex,
      `${ssrExportNameKey}(${JSON.stringify(name)}, () => { try { return ${local} } catch {} });\n`,
    )
  }
  return defineExport
}
