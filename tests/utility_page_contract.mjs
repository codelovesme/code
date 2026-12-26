// Code, https://github.com/codelovesme/code. Copyright 2026 codelovesme. Code Language License.
// Direct host-value edge cases supplement the actual wasm/native fixtures.
// math, strings and arrays have no page half: their edge cases run on every
// backend (tests/utility_edges.code) and as Rust tests in their crates.
import { readFileSync } from 'node:fs';
import { runInThisContext } from 'node:vm';
import assert from 'node:assert/strict';
const root = new URL('../crates/modules/', import.meta.url);
const dispatch = (name) => runInThisContext('(' + readFileSync(new URL(name + '/page.mjs', root), 'utf8') + ')')({})[1];
const time = dispatch('time');
const RealDate = Date;
try {
  globalThis.Date = class extends RealDate {
    static now() { return 1790000000123; }
    getTimezoneOffset() { return -330; }
  };
  assert.deepEqual(time({ _class: 'Timestamp' }), { _class: 'TimestampResult', value: 1790000000 });
  assert.deepEqual(time({ _class: 'TimezoneOffset' }), { _class: 'TimezoneOffsetResult', value: 330 });
} finally { globalThis.Date = RealDate; }
assert.equal(time({ _class: 'Unknown' }), null);
console.log('utility browser edge contracts passed');
