// node tools/view_test.mjs: the sums of the window's 3D view (src/gui.html), on numbers worked out by hand. No cargo test runs the page's
// script.
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';

const page = fs.readFileSync(new URL('../src/gui.html', import.meta.url), 'utf8');
// a top-level function or object of the page, up to the line that closes it at the first column
const part = start => {
  const from = page.indexOf('\n' + start);
  assert(from >= 0, `the page has no ${start}`);
  return page.slice(from, page.slice(from + 1).search(/^};?\r?$/m) + from + 3);
};
const near = (got, want, what) => { assert.equal(got.length, want.length, what); want.forEach((w, i) => assert(Math.abs(got[i] - w) < 1e-5, `${what}: ${[...got]} is not ${want}`)); };

// the way a picture runs on a square that faces the eye: its right to the right and its top up, so a normal map's green goes up. Mirrored,
// its right runs left and the top is on the other side of it. A corner without an area gives nothing
const { rightward } = vm.runInNewContext(part('function rightward(') + '\n;({ rightward })', { Float32Array, Math });
const square = Float32Array.of(0, 0, 0, 1, 0, 0, 1, 1, 0, 0, 1, 0), corners = Uint32Array.of(0, 1, 2, 0, 2, 3), turned = [];
for (const uv of [[0, 1, 1, 1, 1, 0, 0, 0], [1, 1, 0, 1, 0, 0, 1, 0]]) {
  const r = rightward(square, Float32Array.from(uv), corners);
  const [x, y, z, side] = r.slice(0, 4), long = Math.hypot(x, y, z);
  // the top: what the view adds the green along, with the square's own direction (0, 0, 1)
  turned.push([x / long, y / long, z / long], [-y / long * side, x / long * side, 0]);
}
near(turned.flat(), [1, 0, 0, 0, 1, 0, -1, 0, 0, 0, 1, 0], 'the right and the top of a picture');
near(rightward(square, new Float32Array(8), corners), [0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 1], 'a picture without a place');
console.log('the 3D view: ok');
