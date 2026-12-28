// The waterfall's themes (Resources/web/themes.js). Run: node --test Tests/web/themes.test.js
"use strict";
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const web = path.join(__dirname, "../../Resources/web");
// The page loads it as a plain script, so its names are globals.
const { WF_THEMES, wfColors, contrast } = vm.runInNewContext(
  fs.readFileSync(path.join(web, "themes.js"), "utf8") + ";({ WF_THEMES, wfColors, contrast })");
const NOISE = 54, STRONG = 210; // typical levels of band noise and a strong signal

test("every theme has its own id and name, and a group", () => {
  assert.equal(WF_THEMES.length, 46);
  for (const key of ["id", "name"]) assert.equal(new Set(WF_THEMES.map((t) => t[key])).size, 46, key);
  assert.deepEqual([...new Set(WF_THEMES.map((t) => t.group))], ["QSO Studio", "Dark", "Light", "Night", "Mono", "WSJT-X"]);
  assert.equal(WF_THEMES[0].id, "classic");
});

test("every ramp has 256 whole colors", () => {
  for (const t of WF_THEMES) {
    const { ramp } = wfColors(t.id);
    assert.equal(ramp.length, 256, t.name);
    for (const c of ramp) assert.ok(c.length === 3 && c.every((v) => Number.isInteger(v) && v >= 0 && v <= 255), `${t.name}: ${c}`);
  }
});

test("Classic is unchanged, and an unknown theme gets it", () => {
  for (const id of ["classic", "gone", null]) {
    const c = wfColors(id);
    // As before there were themes, give or take rounding.
    for (const [i, was] of [[0, [0, 0, 26]], [54, [5, 25, 152]], [112, [48, 94, 230]], [150, [218, 222, 49]], [200, [255, 176, 0]], [255, [255, 38, 0]]])
      assert.ok(was.every((v, n) => Math.abs(v - c.ramp[i][n]) <= 1), `level ${i}: ${c.ramp[i]}`);
    assert.deepEqual([c.tx, c.rx, c.outline, c.scale, c.spectrum, c.trace],
      ["#ff3333", "#33e64d", null, "#1f1f1f", "rgb(5,15,107)", "#4dff4d"]);
  }
});

test("signals stand out from the noise", () => {
  for (const t of WF_THEMES.filter((t) => t.id !== "wsjtx-rainbow")) { // Rainbow tells them apart by hue
    const { ramp } = wfColors(t.id);
    assert.ok(contrast(ramp[NOISE], ramp[STRONG]) >= 2, `${t.name}: ${contrast(ramp[NOISE], ramp[STRONG]).toFixed(2)}`);
  }
});

test("lines and text can be seen in every theme", () => {
  for (const t of WF_THEMES.slice(1)) {
    const c = wfColors(t.id), at = (a, b) => contrast(a, b);
    assert.ok(at(c.scaleInk, c.scale) >= 4.5, `${t.name}: scale ${at(c.scaleInk, c.scale).toFixed(2)}`);
    assert.ok(at(c.ink, c.ramp[NOISE]) >= 3, `${t.name}: pointer ${at(c.ink, c.ramp[NOISE]).toFixed(2)}`);
    assert.ok(at(c.trace, c.spectrum) >= 3, `${t.name}: spectrum ${at(c.trace, c.spectrum).toFixed(2)}`);
    for (const m of ["tx", "rx"])
      assert.ok(c.outline ? at(c.outline, c.ramp[NOISE]) >= 3 : at(c[m], c.ramp[NOISE]) >= 2.5, `${t.name}: ${m} ${at(c[m], c.ramp[NOISE]).toFixed(2)}`);
    assert.notEqual(c.tx, c.rx, t.name);
  }
});

test("the page loads the themes before the app", () => {
  const html = fs.readFileSync(path.join(web, "index.html"), "utf8");
  assert.ok(html.indexOf("/themes.js") > 0 && html.indexOf("/themes.js") < html.indexOf("/app.js"));
  assert.match(html, /<select[^>]*id="wfTheme"/);
});
