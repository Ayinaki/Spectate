import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const script = fileURLToPath(new URL('./chat-browser.mjs', import.meta.url));

function run(args) {
  return spawnSync(process.execPath, [script, ...args], { encoding: 'utf8' });
}

test('chat-browser prints a measurement and exits cleanly', () => {
  const result = run(['--lines', '120', '--runs', '1']);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /run 1: 120 lines/);
  assert.match(result.stdout, /median: 120 lines, parse [0-9.]+ ms, render [0-9.]+ ms/);
  assert.match(result.stdout, /nodes \d+/);
});

test('chat-browser help exits cleanly', () => {
  const result = run(['--help']);
  assert.equal(result.status, 0, result.stderr);
  assert.match(result.stdout, /Usage: node tools\/perf\/chat-browser\.mjs/);
});
