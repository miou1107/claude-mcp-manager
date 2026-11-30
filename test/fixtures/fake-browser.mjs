// Stands in for the default browser in tests: follows the authorization redirect to the
// 127.0.0.1 callback, and records that it was opened.
import fs from "node:fs";

const url = process.argv[2];
if (process.env.CMM_FAKE_BROWSER_LOG) fs.appendFileSync(process.env.CMM_FAKE_BROWSER_LOG, `${url}\n`);
if (process.env.CMM_FAKE_BROWSER_DELAY) await new Promise((r) => setTimeout(r, Number(process.env.CMM_FAKE_BROWSER_DELAY)));
try {
  await fetch(url, { redirect: "follow" });
} catch (e) {
  fs.appendFileSync(process.env.CMM_FAKE_BROWSER_LOG || "/dev/null", `error ${e.message}\n`);
}
