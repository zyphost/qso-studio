// The lines at the foot of the Working panel. Run with: node --test Tests/web/contact.test.js
const test = require("node:test"), assert = require("node:assert/strict"), fs = require("node:fs"), path = require("node:path");
const app = fs.readFileSync(path.join(__dirname, "../../Resources/web/app.js"), "utf8");
const source = app.match(/^function contactEvents\([\s\S]*?^}/m);
const contactEvents = source && new Function(`${source[0]}; return contactEvents;`)();
const list = (...lines) => lines.map((text) => ({ t: "14:32", text }));
const texts = (events, call) => contactEvents(events, call).map((e) => e.text);

const moved = list("New country: calling YV5YMA", "Working YV5YMA (Venezuela)", "Moved on from W1AW/2NJ",
  "W1AW/2NJ is working someone else, moving on", "Working W1AW/2NJ");

test("only what happened since this station was picked", () => {
  assert.deepEqual(texts(moved, "YV5YMA"), ["New country: calling YV5YMA", "Working YV5YMA (Venezuela)"]);
  assert.deepEqual(texts(moved.slice(4), "W1AW/2NJ"), ["Working W1AW/2NJ"]);
});

test("a warning during the contact stays", () => {
  const events = [...list("SWR 2.1 is high"), ...moved];
  assert.equal(texts(events, "YV5YMA")[0], "SWR 2.1 is high");
});

test("a call that only starts the same isn't this station", () => {
  assert.deepEqual(texts(list("Working W1AW/2NJ", "Working W1AW"), "W1AW"), ["Working W1AW/2NJ", "Working W1AW"]);
});

test("with no station, or its start no longer listed, the latest lines", () => {
  assert.equal(contactEvents(moved, ""), moved);
  assert.equal(contactEvents(moved, "K1ABC"), moved);
});
