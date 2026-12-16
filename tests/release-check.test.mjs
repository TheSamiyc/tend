// Tests for scripts/check-release.mjs: node --test tests/
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { compareVersions, verifySignature } from "../scripts/check-release.mjs";

// Makes a key pair and signs files the way `tauri signer` (minisign) does.
function signer() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(12);
  const keyId = Buffer.from("0102030405060708", "hex");
  const pubFile = `untrusted comment: minisign public key\n${Buffer.concat([Buffer.from("Ed"), keyId, raw]).toString("base64")}\n`;
  return {
    publicKey: Buffer.from(pubFile).toString("base64"),
    sign(data, comment = "file:test") {
      const hash = createHash("blake2b512").update(data).digest();
      const sig = sign(null, hash, privateKey);
      const global = sign(null, Buffer.concat([sig, Buffer.from(comment)]), privateKey);
      const file = [
        "untrusted comment: signature from tauri secret key",
        Buffer.concat([Buffer.from("ED"), keyId, sig]).toString("base64"),
        `trusted comment: ${comment}`,
        global.toString("base64"),
        "",
      ].join("\n");
      return Buffer.from(file).toString("base64");
    },
  };
}

test("a signed file verifies", () => {
  const s = signer();
  const data = Buffer.from("installer bytes");
  assert.equal(verifySignature(data, s.sign(data), s.publicKey), "file:test");
});

test("a changed file is refused", () => {
  const s = signer();
  const sig = s.sign(Buffer.from("installer bytes"));
  assert.throws(() => verifySignature(Buffer.from("installer bytez"), sig, s.publicKey), /doesn't match/);
});

test("another key's signature is refused", () => {
  const a = signer();
  const b = signer();
  const data = Buffer.from("installer bytes");
  assert.throws(() => verifySignature(data, b.sign(data), a.publicKey), /doesn't match/);
});

test("a changed trusted comment is refused", () => {
  const s = signer();
  const data = Buffer.from("installer bytes");
  const text = Buffer.from(s.sign(data), "base64").toString().replace("file:test", "file:evil");
  assert.throws(() => verifySignature(data, Buffer.from(text).toString("base64"), s.publicKey), /comment was changed/);
});

test("versions compare by number, not by text", () => {
  assert.ok(compareVersions("0.10.0", "0.9.0") > 0);
  assert.ok(compareVersions("v0.3.0", "0.2.0") > 0);
  assert.equal(compareVersions("1.2.3", "v1.2.3"), 0);
  assert.ok(compareVersions("0.2.0", "0.2.1") < 0);
});

test("release notes are the version's own section", async () => {
  const { notesFor } = await import("../scripts/release-notes.mjs");
  const log = "# Changes\n\nIntro.\n\n## 0.3.0\n\n- New\n- More\n\n## 0.2.0\n\n- Old\n";
  assert.equal(notesFor(log, "0.3.0"), "- New\n- More");
  assert.equal(notesFor(log, "0.2.0"), "- Old");
  assert.equal(notesFor(log, "0.4.0"), null);
  assert.equal(notesFor("## 0.3.0\n\n## 0.2.0\n- Old", "0.3.0"), null);
  assert.equal(notesFor(log, "0.3"), null);
});
