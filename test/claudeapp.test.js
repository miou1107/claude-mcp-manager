import { test } from "node:test";
import assert from "node:assert/strict";
import { runningProfileFromPs, reopenArgs } from "../src/claudeApp.js";

const HOME = "/Users/demo";
const DEFAULT = `${HOME}/Library/Application Support/Claude`;

test("the account folder Claude was started with is read from the process list", () => {
  const ps = [
    "/Applications/Claude.app/Contents/Helpers/disclaimer --pgroup -- /x/claude",
    `/Applications/Claude.app/Contents/MacOS/Claude --user-data-dir=${HOME}/Library/Application Support/Claude_Profile2`,
  ].join("\n");
  assert.equal(runningProfileFromPs(ps, DEFAULT), `${HOME}/Library/Application Support/Claude_Profile2`);
});

test("Claude started without a folder is the default account", () => {
  assert.equal(runningProfileFromPs("/Applications/Claude.app/Contents/MacOS/Claude\n", DEFAULT), DEFAULT);
});

test("no running Claude gives no folder", () => {
  assert.equal(runningProfileFromPs("/usr/bin/zsh\n", DEFAULT), null);
});

test("reopening always names the folder, so another account is never opened instead", () => {
  assert.deepEqual(reopenArgs(`${HOME}/Library/Application Support/Claude_Profile2`),
    ["-n", "-a", "Claude", "--args", `--user-data-dir=${HOME}/Library/Application Support/Claude_Profile2`]);
  assert.deepEqual(reopenArgs(null), ["-a", "Claude"]);
});
