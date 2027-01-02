// The web viewer's decryption against a file sealed by squad itself
// (src/tests/secretsync.rs holds the same fake values).
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { openVault, parseLink, download, Expired, NotVault, WrongPassword } from '../docs/vault.js';

const { argon2id } = createRequire(import.meta.url)('../docs/vendor/argon2.umd.min.js');
const data = new Uint8Array(readFileSync(new URL('viewer-fixture.bin', import.meta.url)));
const password = 'correct horse battery';

assert.deepEqual(await openVault(data, password, argon2id), [
  ['EMPTY', ''],
  ['KOREAN', '한글 😀'],
  ['LINES', 'one\ntwo\n'],
  ['PLAIN', 'abc123'],
  ['QUOTES', 'a "b" \'c\' \\d'],
  ['TRIPLE', 'x \'\'\' y """ z'],
]);
await assert.rejects(openVault(data, 'wrong horse battery', argon2id), WrongPassword);
const changed = data.slice();
changed[changed.length - 1] ^= 1;
await assert.rejects(openVault(changed, password, argon2id), WrongPassword);
await assert.rejects(openVault(data.slice(0, 40), password, argon2id), NotVault);
await assert.rejects(openVault(new TextEncoder().encode('x'.repeat(100)), password, argon2id), NotVault);
const link = parseLink('#r=me/agentsquad-sync&t=github_pat_x_1');
assert.deepEqual(link, { repo: 'me/agentsquad-sync', token: 'github_pat_x_1' });
for (const bad of ['', '#r=me/..&t=x', '#r=a/b/c&t=x', '#r=me/x', '#r=me/x%3Fa&t=y']) assert.equal(parseLink(bad), null, bad);
const github = status => async (url, init) => {
  assert.equal(url, 'https://api.github.com/repos/me/agentsquad-sync/contents/secrets.bin');
  assert.equal(init.headers.Authorization, 'Bearer github_pat_x_1');
  return new Response(status === 200 ? data : '', { status });
};
assert.deepEqual(await download(link, github(200)), data);
await assert.rejects(download(link, github(401)), Expired);
console.log('viewer ok');
