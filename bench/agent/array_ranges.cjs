// Pass the absolute path of the emitted base/common directory.
const assert = require('node:assert/strict');
const { test } = require('node:test');
const { findAsync } = require(process.argv[2] + '/arrays.js');
const api = require(process.argv[2] + '/arraysFind.js');
const values = Object.freeze([7, 2, 5, 9]);
for (const [dir, start, stop, expected] of [
  ['First', -4, 2, [0, 1]], ['First', 3, 9, [3]], ['First', 2, 2, []],
  ['Last', 7, 1, [3, 2]], ['Last', 1, -8, [1, 0]], ['Last', 1, 2, []]
]) {
  test(dir + ' ' + start + '..' + stop, () => {
    for (const suffix of ['', 'Idx']) {
      const fn = api['find' + dir + suffix];
      const seen = [];
      assert.equal(fn(values, (x, i) => { seen.push(i); return false; }, start, stop),
        suffix ? -1 : undefined);
      assert.deepEqual(seen, expected);
      if (expected.length) assert.equal(fn(values, () => true, start, stop),
        suffix ? expected[0] : values[expected[0]]);
    }
  });
}
test('invalid bounds', async () => {
  for (const [lo, hi] of [[1.5, 3], [0, NaN], [0, Infinity]]) {
    const fail = () => assert.fail('predicate invoked');
    for (const k of ['findFirst','findFirstIdx','findLast','findLastIdx'])
      assert.throws(() => api[k](values, fail, lo, hi), RangeError);
    await assert.rejects(findAsync(values, fail, lo, hi), RangeError);
  }
});
test('async order and clipping', async () => {
  const starts = [], done = [];
  let finished = false;
  const result = findAsync(values, (x, i) => new Promise(resolve => {
    starts.push(i); done[i] = resolve;
  }), 1, 3).then(x => { finished = true; return x; });
  assert.deepEqual(starts, [1,2]);
  done[2](true);
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(finished, false);
  done[1](true);
  assert.equal(await result, 2);
  assert.equal(await findAsync(values, async () => true, -2, 8), 7);
  assert.equal(await findAsync(values, async () => true, 2, 2), undefined);
});
test('default behavior', async () => {
  assert.equal(api.findLast(values, x => x < 8), 5);
  assert.equal(api.findFirstIdx(values, x => x === 9), 3);
  assert.equal(await findAsync(values, async x => x === 2), 2);
});
