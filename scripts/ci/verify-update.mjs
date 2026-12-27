// Checks an update file against its .sig the way an installed copy does: with
// the public key in tauri.conf.json. Both are minisign files in base64.
//
//   node scripts/ci/verify-update.mjs <file>   # reads <file>.sig beside it
import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync } from "node:fs";
import { basename } from "node:path";

const fail = (message) => {
  console.error(`::error::${message}`);
  process.exit(1);
};

const file = process.argv[2];
if (!file) fail("usage: verify-update.mjs <file>");

const lines = (base64) =>
  Buffer.from(base64.trim(), "base64").toString("utf8").split("\n");
const conf = JSON.parse(readFileSync("src-tauri/tauri.conf.json", "utf8"));
// A key line is "Ed", an 8-byte key id and the 32-byte key.
const key = Buffer.from(lines(conf.plugins.updater.pubkey)[1], "base64");
// Then the signature: "ED" (the file is hashed first), the key id, 64 bytes.
const [, signatureLine, comment = "", globalLine = ""] = lines(
  readFileSync(`${file}.sig`, "utf8"),
);
const signature = Buffer.from(signatureLine ?? "", "base64");
const name = basename(file);
if (key.length !== 42) fail("The public key in tauri.conf.json is malformed");
if (signature.length !== 74 || signature.toString("latin1", 0, 2) !== "ED")
  fail(`${name}: the signature is malformed`);
if (!signature.subarray(2, 10).equals(key.subarray(2, 10)))
  fail(`${name}: signed with a different key than the app expects`);

const publicKey = createPublicKey({
  key: { kty: "OKP", crv: "Ed25519", x: key.toString("base64url", 10) },
  format: "jwk",
});
const digest = createHash("blake2b512").update(readFileSync(file)).digest();
if (!verify(null, digest, publicKey, signature.subarray(10)))
  fail(`${name}: the signature doesn't fit the file`);
// The second signature covers the first one and its comment.
const trusted = Buffer.concat([
  signature.subarray(10),
  Buffer.from(comment.replace(/^trusted comment: /, "")),
]);
if (!verify(null, trusted, publicKey, Buffer.from(globalLine, "base64")))
  fail(`${name}: the signature's comment was changed`);
console.log(`${name}: signature fits`);
