export function km(value: number | string): number {
  if (typeof value === "string") {
    const parsed = Number.parseFloat(value.replace("km", ""));
    if (Number.isNaN(parsed)) {
      throw new Error(`bad distance: ${value}`);
    }
    return parsed;
  }
  return value;
}
