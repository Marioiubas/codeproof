export type Result<T> = { ok: true; value: T } | { ok: false; error: string }

export interface Address {
  line1: string
  postalCode: string
  country: string
}

export async function validateAddress(address: Address): Promise<Result<Address>> {
  // TODO: call the address-verification provider
  return { ok: true, value: address }
}
