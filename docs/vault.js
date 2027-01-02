// Opens `secrets.bin` from `squad secret sync` (format: src/secretsync.rs).
import { xchacha20poly1305 } from './vendor/noble/chacha.js';
import { parse } from './vendor/toml/parse.js';

const MAGICS = ['SQSEC1', 'SQSEC2', 'SQSEC3', 'SQSEC4'];
const HEAD = 6 + 16; // magic, salt
const NONCE = 24;

/** The `{repo, token}` a phone link carries in its `#`, or null. */
export function parseLink(hash) {
  const p = new URLSearchParams(hash.replace(/^#/, ''));
  const repo = p.get('r') ?? '', token = p.get('t') ?? '';
  const ok = /^[A-Za-z0-9-]+\/[A-Za-z0-9._-]+$/.test(repo) && !/\/\.\.?$/.test(repo) && /^\w+$/.test(token);
  return ok ? { repo, token } : null;
}

export class Expired extends Error {}

/** The vault file of `link`'s repository, fetched now. */
export async function download({ repo, token }, fetch) {
  const res = await fetch(`https://api.github.com/repos/${repo}/contents/secrets.bin`, {
    headers: { Accept: 'application/vnd.github.raw+json', Authorization: `Bearer ${token}` },
    cache: 'no-store',
  });
  if ([401, 403, 404].includes(res.status)) throw new Expired();
  if (!res.ok) throw new Error(`GitHub HTTP ${res.status}`);
  return new Uint8Array(await res.arrayBuffer());
}

export class NotVault extends Error {}
export class WrongPassword extends Error {}

/** The secrets in `bytes` as [name, value] pairs, sorted by name. */
export async function openVault(bytes, password, argon2id) {
  const magic = String.fromCharCode(...bytes.subarray(0, 6));
  // 16: the authentication tag.
  if (!MAGICS.includes(magic) || bytes.length < HEAD + NONCE + 16) throw new NotVault();
  if (!password) throw new WrongPassword();
  const key = await argon2id({
    password,
    salt: bytes.slice(6, HEAD),
    parallelism: 1,
    iterations: 3,
    memorySize: 64 * 1024,
    hashLength: 32,
    outputType: 'binary',
  });
  let plain;
  try {
    const nonce = bytes.slice(HEAD, HEAD + NONCE);
    plain = xchacha20poly1305(key, nonce, bytes.slice(0, HEAD)).decrypt(bytes.slice(HEAD + NONCE));
  } catch {
    throw new WrongPassword();
  } finally {
    key.fill(0);
  }
  const vars = parse(new TextDecoder().decode(plain)).vars ?? [];
  plain.fill(0);
  // A name with `/` is a prompt, skill or other shared item, not a secret.
  return vars
    .filter(v => !v.key.includes('/'))
    .map(v => [v.key, v.value])
    .sort((a, b) => a[0].localeCompare(b[0]));
}
