import test from "node:test";
import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
import {runInNewContext} from "node:vm";

// Observe the actual headline or a single expanded port detail in app.js,
// stopping before unrelated rendering.
// No live DOM, network, video, or other page action is required.
const app = readFileSync(new URL("../site/app.js", import.meta.url), "utf8");
function readings(contents, part = "readings") {
  const stop = Symbol("requested rendering observed");
  let headline;
  const nodes = new Map();
  const makeNode = () => ({addEventListener() {}, querySelector() { return {}; }});
  if (part === "readings") {
    nodes.set("readings", {set innerHTML(value) { headline = value; throw stop; }});
  } else {
    nodes.set("port-search", {...makeNode(), value: ""});
    nodes.set("port-filter", {...makeNode(), value: "all"});
    nodes.set("port-sort", {...makeNode(), value: "name"});
    const row = {
      open: false,
      addEventListener(event, callback) { assert.equal(event, "toggle"); callback(); },
      insertAdjacentHTML(where, value) { assert.equal(where, "beforeend"); headline = value; throw stop; },
    };
    nodes.set("ports", {querySelectorAll(selector) { assert.equal(selector, ".mod"); return [row]; }});
  }
  const data = {
    repo: "example/project", generated: "2026-01-01T00:00:00Z", areas: [],
    ports: contents.map(c => ({name: c.name, owner: "Example", state: "doing"})),
    openPrs: [], mergedWeek: [],
    totals: {merged7: 0, closed7: 0, openPrs: 0, scenarios: {bot: 0, client: 0}},
  };
  try {
    runInNewContext(app, {
      window: {PROGRESS: data, COVERAGE: {ports: contents}, addEventListener() {}},
      document: {
        getElementById(id) {
          if (!nodes.has(id)) nodes.set(id, makeNode());
          return nodes.get(id);
        },
        querySelectorAll() { return []; },
      },
      location: {hash: ""}, matchMedia() { return {matches: false}; },
    });
    assert.fail("app did not submit the requested rendering");
  } catch (error) {
    if (error !== stop) throw error;
  }
  return headline;
}

test("current content headline excludes both label and historical counts", () => {
  const headline = readings([
    {name: "Catalog", content_basis: "registry-catalog", done: 12, total: 15, mechanics: {done: 2, total: 3}},
    {name: "Recipes", content_basis: "recipe-files", done: 2, total: 5, mechanics: {done: 3, total: 3}},
    {name: "Labels", content_basis: "language-label-estimate", done: 201, total: 300},
    {name: "Historical", content_basis: "historical-label-estimate", done: 370, total: 384},
    {name: "Unknown", content_basis: "unavailable"},
  ]);
  assert.match(headline, /Current catalog \/ recipe matches<\/dt><dd>14 \/ 20 \(2\/5 current ports; 2 label\/historical rows excluded\)<\/dd>/);
  assert.match(headline, /Mechanics checked<\/dt><dd>5 \/ 6<\/dd>/);
  assert.doesNotMatch(headline, /585 \/ 704/);
});

test("only historical and unavailable data do not fabricate a current total", () => {
  const headline = readings([
    {name: "Historical registry", content_basis: "historical-registry-catalog", done: 8, total: 9},
    {name: "Historical recipes", content_basis: "historical-recipe-files", done: 2, total: 3},
    {name: "Missing cache", content_basis: "unavailable"},
  ]);
  assert.match(headline, /Current catalog \/ recipe matches<\/dt><dd>Unavailable \(0\/3 current ports; 2 label\/historical rows excluded\)<\/dd>/);
  assert.doesNotMatch(headline, /10 \/ 12/);
});

test("manual receipt details show their real basis, not the legacy not-counted note", () => {
  const manual = {name: "Manual example", slug: null, scenarios: {bot: 0, client: 0}};
  const measured = readings([{
    ...manual, content_basis: "recipe-files", done: 2, total: 3, kinds: {recipe: [2, 3]},
    missing: [["recipe", "own_namespace:nested/same"]],
  }], "detail");
  assert.match(measured, /Content basis: recipe IDs\. Recipe-file IDs matched against the port's recipe files\./);
  assert.match(measured, /<code>own_namespace:nested\/same<\/code>/);
  assert.doesNotMatch(measured, /Not on Modrinth|content is not counted/);

  const unavailable = readings([{...manual, content_basis: "unavailable", content_reason: "pin mismatch"}], "detail");
  assert.match(unavailable, /Content unavailable: pin mismatch\. No absence or completion is inferred\./);
  assert.doesNotMatch(unavailable, /Not on Modrinth|content is not counted/);

  const unmeasured = readings([manual], "detail");
  assert.match(unmeasured, /Not on Modrinth, so its content is not counted\./);
  assert.doesNotMatch(unmeasured, /Content basis:|Content unavailable:/);
});
