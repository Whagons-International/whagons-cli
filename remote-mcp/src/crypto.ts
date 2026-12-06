export interface EncryptedPayload {
  v: 1;
  iv: string;
  ct: string;
}

const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export function encodeBase64(bytes: Uint8Array): string {
  let binary = "";
  for (let i = 0; i < bytes.length; i++) {
    binary += String.fromCharCode(bytes[i]!);
  }
  return btoa(binary);
}

export function decodeBase64(input: string): Uint8Array {
  const normalized = input.trim();
  const binary = atob(normalized);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

export function encodeBase64Url(bytes: Uint8Array): string {
  return encodeBase64(bytes)
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/g, "");
}

export function randomToken(byteLength = 32): string {
  const bytes = new Uint8Array(byteLength);
  crypto.getRandomValues(bytes);
  return encodeBase64Url(bytes);
}

export function randomHex(byteLength = 16): string {
  const bytes = new Uint8Array(byteLength);
  crypto.getRandomValues(bytes);
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i]!.toString(16).padStart(2, "0");
  }
  return out;
}

export async function sha256Bytes(input: string): Promise<Uint8Array> {
  const digest = await crypto.subtle.digest("SHA-256", textEncoder.encode(input));
  return new Uint8Array(digest);
}

export async function sha256Hex(input: string): Promise<string> {
  const bytes = await sha256Bytes(input);
  let out = "";
  for (let i = 0; i < bytes.length; i++) {
    out += bytes[i]!.toString(16).padStart(2, "0");
  }
  return out;
}

export async function sha256Base64Url(input: string): Promise<string> {
  const bytes = await sha256Bytes(input);
  return encodeBase64Url(bytes);
}

export function constantTimeEqual(a: Uint8Array, b: Uint8Array): boolean {
  const maxLen = Math.max(a.length, b.length);
  let diff = a.length ^ b.length;
  for (let i = 0; i < maxLen; i++) {
    diff |= (a[i] ?? 0) ^ (b[i] ?? 0);
  }
  return diff === 0;
}

const PKCE_VERIFIER_RE = /^[A-Za-z0-9\-._~]{43,128}$/;

export async function verifyPkceS256(
  codeVerifier: string,
  codeChallenge: string,
): Promise<boolean> {
  if (!PKCE_VERIFIER_RE.test(codeVerifier) || !codeChallenge) {
    return false;
  }
  const computed = await sha256Base64Url(codeVerifier);
  return constantTimeEqual(
    textEncoder.encode(computed),
    textEncoder.encode(codeChallenge),
  );
}

async function importAesKey(base64Key: string): Promise<CryptoKey> {
  if (!base64Key || typeof base64Key !== "string") {
    throw new Error("TOKEN_ENCRYPTION_KEY is not configured");
  }
  let raw: Uint8Array;
  try {
    raw = decodeBase64(base64Key);
  } catch {
    throw new Error("TOKEN_ENCRYPTION_KEY is not valid base64");
  }
  if (raw.byteLength !== 32) {
    throw new Error(
      `TOKEN_ENCRYPTION_KEY must decode to exactly 32 bytes (got ${raw.byteLength})`,
    );
  }
  return crypto.subtle.importKey(
    "raw",
    raw,
    { name: "AES-GCM", length: 256 },
    false,
    ["encrypt", "decrypt"],
  );
}

export async function encryptJson<T>(
  value: T,
  base64Key: string,
): Promise<EncryptedPayload> {
  const key = await importAesKey(base64Key);
  const iv = new Uint8Array(12);
  crypto.getRandomValues(iv);
  const plaintext = textEncoder.encode(JSON.stringify(value));
  const ciphertext = await crypto.subtle.encrypt(
    { name: "AES-GCM", iv },
    key,
    plaintext,
  );
  return {
    v: 1,
    iv: encodeBase64(iv),
    ct: encodeBase64(new Uint8Array(ciphertext)),
  };
}

export async function decryptJson<T>(
  payload: EncryptedPayload,
  base64Key: string,
): Promise<T> {
  if (!payload || payload.v !== 1 || !payload.iv || !payload.ct) {
    throw new Error("Invalid encrypted payload format");
  }
  const key = await importAesKey(base64Key);
  const iv = decodeBase64(payload.iv);
  if (iv.byteLength !== 12) {
    throw new Error("Invalid AES-GCM IV length");
  }
  const ciphertext = decodeBase64(payload.ct);
  const plaintext = await crypto.subtle.decrypt(
    { name: "AES-GCM", iv },
    key,
    ciphertext,
  );
  return JSON.parse(textDecoder.decode(plaintext)) as T;
}
