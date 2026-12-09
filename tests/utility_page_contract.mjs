// Direct host-value edge cases supplement the actual wasm/native fixtures.
import { readFileSync } from 'node:fs';
import { runInThisContext } from 'node:vm';
import assert from 'node:assert/strict';
const root = new URL('../crates/modules/', import.meta.url);
const dispatch = (name) => runInThisContext('(' + readFileSync(new URL(name + '/page.mjs', root), 'utf8') + ')')({})[1];
// math has no page half: its edge cases are Rust tests in crates/modules/math.
const strings = dispatch('strings'), time = dispatch('time');
assert.equal(strings({ _class: 'Length', value: 'a😀é' }).value, 3);
assert.equal(strings({ _class: 'Length', value: 'e\u0301' }).value, 2);
assert.equal(strings({ _class: 'Upper', value: 'éclair' }).value, 'éCLAIR');
assert.equal(strings({ _class: 'Trim', value: '\u00a0 x \u00a0' }).value, '\u00a0 x \u00a0');
assert.deepEqual(strings({ _class: 'Split', value: 'a😀😀b', separator: '😀' }).value, ['a', '', 'b']);
assert.equal(strings({ _class: 'Join', value: ['a', 'b'], separator: '😀' }).value, 'a😀b');
const RealDate = Date;
try {
  globalThis.Date = class extends RealDate {
    static now() { return 1790000000123; }
    getTimezoneOffset() { return -330; }
  };
  assert.deepEqual(time({ _class: 'Timestamp' }), { _class: 'TimestampResult', value: 1790000000 });
  assert.deepEqual(time({ _class: 'TimezoneOffset' }), { _class: 'TimezoneOffsetResult', value: 330 });
} finally { globalThis.Date = RealDate; }
assert.equal(strings({ _class: 'Unknown' }), null);
assert.equal(time({ _class: 'Unknown' }), null);
console.log('utility browser edge contracts passed');
// Optional fields distinguish absence from explicit null; all integer checks
// must match the native ABI even for JS values JSON cannot represent.
for (const n of [NaN, Infinity, -Infinity, 0.5, 9007199254740992, null, true]) {
  for (const [name, key] of [['Pad', 'width'], ['Slice', 'start'], ['Slice', 'end']]) {
    assert.deepEqual(strings({ _class: name, value: 'a😀é', [key]: n }), {
      _class: 'Exception', source: 'strings', innerException: null,
      message: `${name} requires a safe integer '${key}' field`,
    });
  }
}
const million = strings({ _class: 'Pad', value: '😀', width: 1000000, fill: 'é😀' }).value;
assert.equal([...million].length, 1000000);
assert.equal(million.endsWith('😀'), true);
assert.equal(strings({ _class: 'Pad', value: '', width: 1000001 })._class, 'Exception');
assert.equal(strings({ _class: 'Slice', value: '😀é', start: -0, end: 9007199254740991 }).value, '😀é');
assert.equal(strings({ _class: 'Replace', value: 'aaa', search: 'aa', replacement: '$&' }).value, '$&a');
const arrays = dispatch('arrays');
for (const name of ['Sum', 'Min', 'Max', 'Sort']) {
  for (const n of [NaN, Infinity, -Infinity]) {
    assert.deepEqual(arrays({ _class: name, value: [n] }), {
      _class: 'Exception', source: 'arrays', innerException: null,
      message: name === 'Sort' ? 'Sort requires finite number or string keys' : `${name} requires an array of finite numbers`,
    });
  }
}
for (const n of [NaN, Infinity, -Infinity, 0.5, 9007199254740992]) {
  for (const key of ['start', 'end']) {
    assert.equal(arrays({ _class: 'Slice', value: [], [key]: n }).message, `Slice requires a safe integer '${key}' field`);
  }
}
for (const name of ['Sum', 'Min', 'Max']) {
  assert.equal(Object.is(arrays({ _class: name, value: [-0] }).value, -0), false);
}
const original = [{ n: 2, id: 'a' }, { n: 1, id: 'b' }, { n: 2, id: 'c' }];
Object.freeze(original);
for (const item of original) Object.freeze(item);
assert.deepEqual(arrays({ _class: 'Sort', value: original, by: 'n', descending: true }).value.map(v => v.id), ['a', 'c', 'b']);
assert.deepEqual(arrays({ _class: 'Reverse', value: original }).value.map(v => v.id), ['c', 'b', 'a']);
assert.equal(arrays({ _class: 'Contains', value: [JSON.parse('{"__proto__":1,"x":2}')], item: JSON.parse('{"x":2,"__proto__":1}') }).value, true);
assert.deepEqual(arrays({ _class: 'Sort', value: [{ '': 2 }, { '': 1 }], by: '' }).value, [{ '': 1 }, { '': 2 }]);
let deepA = 0, deepB = 0;
for (let i = 0; i < 3000; i++) { deepA = [deepA]; deepB = [deepB]; }
assert.equal(arrays({ _class: 'Contains', value: [deepA], item: deepB }).value, true);
assert.equal(arrays({ _class: 'Unknown' }), null);
