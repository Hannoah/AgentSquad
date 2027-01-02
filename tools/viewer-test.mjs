// The web viewer's decryption against a file sealed by squad itself
// (src/tests/secretsync.rs holds the same fake values).
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { openVault, NotVault, WrongPassword } from '../docs/vault.js';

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
console.log('viewer ok');
