import { writeFile } from "node:fs/promises";
import { join } from "node:path";

export interface PyFunction {
  name: string;
  params: Array<{ name: string; type: string }>;
  returns: string;
}

/** Renders a PEP 484 type-stub (.pyi) file for a generated Python client module. */
export function stubFileContents(moduleName: string, fns: PyFunction[]): string {
  const lines = [`# Type stubs for ${moduleName} (generated)`];
  for (const fn of fns) {
    const params = fn.params.map((p) => `${p.name}: ${p.type}`).join(", ");
    lines.push(`def ${fn.name}(${params}) -> ${fn.returns}: ...`);
  }
  return lines.join("\n") + "\n";
}

export async function stubWrite(outDir: string, moduleName: string, fns: PyFunction[]) {
  await writeFile(join(outDir, `${moduleName}.pyi`), stubFileContents(moduleName, fns));
}
