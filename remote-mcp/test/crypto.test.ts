import { describe, expect, it } from "vitest";
import {
  decryptJson,
  encryptJson,
  sha256Base64Url,
  verifyPkceS256,
} from "../src/crypto.js";
import { generateTestKey } from "./helpers.js";

describe("crypto (AES-256-GCM & PKCE S256)", () => {
  it("encrypts and decrypts payloads with unique random IVs", async () => {
    const key = generateTestKey();
    const secret = {
      apiKey: "whg_live_super_secret_token",
      tenantId: "tenant_1",
      clientName: "Claude",
    };

    const enc1 = await encryptJson(secret, key);
    const enc2 = await encryptJson(secret, key);

    expect(enc1.v).toBe(1);
    expect(enc1.iv).not.toBe(enc2.iv);
    expect(enc1.ct).not.toBe(enc2.ct);
    expect(JSON.stringify(enc1)).not.toContain(secret.apiKey);

    const dec1 = await decryptJson<typeof secret>(enc1, key);
    const dec2 = await decryptJson<typeof secret>(enc2, key);
    expect(dec1).toEqual(secret);
    expect(dec2).toEqual(secret);
  });

  it("rejects tampered ciphertext or wrong decryption key", async () => {
    const key1 = generateTestKey();
    const key2 = generateTestKey();
    const enc = await encryptJson({ apiKey: "whg_secret" }, key1);

    await expect(decryptJson(enc, key2)).rejects.toThrow();

    const tampered = {
      ...enc,
      ct: enc.ct.slice(0, -4) + (enc.ct.endsWith("AAAA") ? "BBBB" : "AAAA"),
    };
    await expect(decryptJson(tampered, key1)).rejects.toThrow();
  });

  it("rejects invalid or wrong-length TOKEN_ENCRYPTION_KEY", async () => {
    await expect(encryptJson({ a: 1 }, "")).rejects.toThrow(
      /TOKEN_ENCRYPTION_KEY/,
    );
    await expect(encryptJson({ a: 1 }, "c2hvcnQ=")).rejects.toThrow(
      /exactly 32 bytes/,
    );
  });

  it("validates PKCE S256 strictly", async () => {
    const verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const challenge = await sha256Base64Url(verifier);

    expect(await verifyPkceS256(verifier, challenge)).toBe(true);
    expect(await verifyPkceS256(verifier + "x", challenge)).toBe(false);
    expect(await verifyPkceS256("too-short", challenge)).toBe(false);
    expect(
      await verifyPkceS256("invalid chars!".repeat(5), challenge),
    ).toBe(false);
  });
});
