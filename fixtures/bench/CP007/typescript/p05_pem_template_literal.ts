import { createSign } from "node:crypto";

const PRIVATE_KEY = `-----BEGIN PRIVATE KEY-----
MIIEvgIBADANBgkqhkiG9w0BAQEFAASCBKgwggSkAgEAAoIBAQDFAKEbench0ts0k
ey0not0a0real0private0key000000000000000000000000000000000000000
-----END PRIVATE KEY-----`;

export function signWebhook(payload: string): string {
  const signer = createSign("RSA-SHA256");
  signer.update(payload);
  signer.end();
  return signer.sign(PRIVATE_KEY, "base64");
}
