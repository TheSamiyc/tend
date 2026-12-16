// Checks a published release the way an installed copy of tend sees it.
//
//   node scripts/check-release.mjs 0.3.0 [--from 0.2.0]
//
// It fetches latest.json from the same address the updater uses, checks that
// it names the expected version, downloads the Windows installer it points
// to and verifies its signature against the public key in tauri.conf.json
// (the same check the updater makes before installing), and checks that the
// Android APK the phone opens is there. With --from, it also checks that a
// copy running that older version would be offered this one.
//
// The release workflow runs it after publishing. It needs no secrets.

import { readFileSync } from "node:fs";
import { createHash, createPublicKey, verify } from "node:crypto";
import { fileURLToPath } from "node:url";

const root = new URL("..", import.meta.url);

/** Reads a minisign public key as tauri.conf.json stores it (base64 of the key file). */
export function parsePublicKey(stored) {
  const lines = Buffer.from(stored, "base64").toString("utf8").trim().split("\n");
  const raw = Buffer.from(lines[lines.length - 1].trim(), "base64");
  if (raw.length !== 42 || raw.toString("latin1", 0, 2) !== "Ed") throw new Error("not a minisign public key");
  return { keyId: raw.subarray(2, 10), key: raw.subarray(10) };
}

/** Reads a minisign signature as latest.json and the .sig files store it. */
export function parseSignature(stored) {
  const lines = Buffer.from(stored, "base64").toString("utf8").replace(/\r/g, "").split("\n");
  const sig = Buffer.from(lines[1].trim(), "base64");
  const trusted = lines[2] ?? "";
  if (sig.length !== 74 || !trusted.startsWith("trusted comment: ")) throw new Error("not a minisign signature");
  return {
    algorithm: sig.toString("latin1", 0, 2),
    keyId: sig.subarray(2, 10),
    signature: sig.subarray(10),
    trustedComment: trusted.slice("trusted comment: ".length),
    globalSignature: Buffer.from((lines[3] ?? "").trim(), "base64"),
  };
}

function ed25519(key) {
  // An Ed25519 public key in SPKI form is a fixed 12-byte header and the key.
  const der = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), key]);
  return createPublicKey({ key: der, format: "der", type: "spki" });
}

/** Throws unless `signature` is a valid signature of `data` by `publicKey`. */
export function verifySignature(data, signature, publicKey) {
  const pub = parsePublicKey(publicKey);
  const sig = parseSignature(signature);
  if (!sig.keyId.equals(pub.keyId)) throw new Error("signed with a different key");
  const key = ed25519(pub.key);
  let message;
  if (sig.algorithm === "ED") message = createHash("blake2b512").update(data).digest();
  else if (sig.algorithm === "Ed") message = data;
  else throw new Error(`unknown signature algorithm ${sig.algorithm}`);
  if (!verify(null, message, key, sig.signature)) throw new Error("the signature doesn't match the file");
  const global = Buffer.concat([sig.signature, Buffer.from(sig.trustedComment, "utf8")]);
  if (!verify(null, global, key, sig.globalSignature)) throw new Error("the signature's comment was changed");
  return sig.trustedComment;
}

/** Compares two x.y.z versions: negative, zero or positive. */
export function compareVersions(a, b) {
  const pa = a.replace(/^v/, "").split(".").map(Number);
  const pb = b.replace(/^v/, "").split(".").map(Number);
  for (let i = 0; i < 3; i++) if (pa[i] !== pb[i]) return pa[i] - pb[i];
  return 0;
}

async function get(url, what) {
  for (let attempt = 1; ; attempt++) {
    try {
      const res = await fetch(url, { redirect: "follow" });
      if (!res.ok) throw new Error(`${what}: HTTP ${res.status} from ${url}`);
      return res;
    } catch (e) {
      // A just-published release can take a moment to be served everywhere.
      if (attempt >= 5) throw e;
      await new Promise((r) => setTimeout(r, attempt * 5000));
    }
  }
}

async function main(args) {
  const version = args[0];
  const fromIndex = args.indexOf("--from");
  const from = fromIndex >= 0 ? args[fromIndex + 1] : null;
  if (!version || !/^\d+\.\d+\.\d+$/.test(version)) {
    console.error("usage: node scripts/check-release.mjs <version> [--from <older version>]");
    process.exit(2);
  }
  const conf = JSON.parse(readFileSync(new URL("src-tauri/tauri.conf.json", root), "utf8"));
  const { pubkey, endpoints } = conf.plugins.updater;
  const repo = endpoints[0].match(/github\.com\/([^/]+\/[^/]+)\//)[1];

  const latest = await (await get(endpoints[0], "latest.json")).json();
  if (latest.version.replace(/^v/, "") !== version) {
    throw new Error(`latest.json says ${latest.version}, expected ${version}`);
  }
  console.log(`latest.json names ${latest.version}`);
  if (from) {
    if (compareVersions(latest.version, from) <= 0) throw new Error(`${from} would not be offered ${latest.version}`);
    console.log(`a copy running ${from} would be offered it`);
  }

  const windows = latest.platforms?.["windows-x86_64"];
  if (!windows?.url || !windows?.signature) throw new Error("latest.json has no Windows installer");
  if (!windows.url.includes(`/v${version}/`)) throw new Error(`the installer is not from v${version}: ${windows.url}`);
  const installer = Buffer.from(await (await get(windows.url, "installer")).arrayBuffer());
  const comment = verifySignature(installer, windows.signature, pubkey);
  console.log(`installer signature is valid (${installer.length} bytes; ${comment})`);

  const apk = `https://github.com/${repo}/releases/download/v${version}/tend-android.apk`;
  const res = await get(apk, "Android APK");
  const size = Number(res.headers.get("content-length") ?? 0);
  await res.body?.cancel();
  console.log(`Android APK is there${size ? ` (${size} bytes)` : ""}`);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  main(process.argv.slice(2)).catch((e) => {
    console.error(`Release check failed: ${e.message}`);
    process.exit(1);
  });
}
