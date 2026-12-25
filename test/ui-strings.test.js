import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.dirname(path.dirname(fileURLToPath(import.meta.url)));
const page = fs.readFileSync(path.join(ROOT, "src/ui/index.html"), "utf8");
// The marketplace prototype the owner approved on 2026-12-01 (sample data replaced with examples).
const prototype = fs.readFileSync(path.join(ROOT, "docs/prototype/marketplace.html"), "utf8");
// Sign-in tags, API Key, report screenshot and third-party category prototypes, approved by the owner on 2026-12-03;
// connection error reasons, approved on 2026-12-08; recommended cards with sample questions, approved on 2026-12-25.
const laterPrototypes = ["sign-in.html", "api-key.html", "report-screenshot.html", "third-party-categories.html", "error-reasons.html", "recommended-cards.html"]
  .map((f) => fs.readFileSync(path.join(ROOT, "docs/prototype", f), "utf8")).join("\n");

// Chinese text the owner approved on 2026-11-30 for cases the prototype does not show.
const APPROVED_ADDITIONS = [
  "操作失敗，請再試一次",
  "Claude 設定檔無法讀取，未做任何修改",
  "Claude 未自動開啟，請手動開啟",
  "授權完成", "可關閉此頁，回到 Claude", "授權未完成", "請關閉此頁，回到 Claude 再試一次",
  // Version and update button, prototype approved by the owner on 2026-12-01.
  "版本更新", "更新中…", "已更新至 v0.1.2，重新啟動 Claude 後生效",
  // Label for MCP servers that run as a local program, approved with the first prototype.
  "本機程式",
  // Welcome steps and problem report, prototype approved by the owner on 2026-12-02.
  "歡迎使用 MCP 管理", "完成以下三個步驟，即可在 Claude 使用 MCP",
  "安裝需要的 MCP", "在清單上點「安裝」", "重新開啟 Claude", "重新開啟後，才能使用新的 MCP",
  "在對話中直接使用", "首次使用需登入對應服務的帳號", "例：用 OPS 查上個月的營收", "開始使用",
  "回報問題", "例：安裝 OPS 後顯示「有問題」", "送出時會附上作業系統、工具版本與錯誤紀錄", "送出", "已送出回報",
  // Reopen the manager after an update, approved by the owner on 2026-12-03.
  "MCP 管理工具已更新至 v1.0.2", "重新開啟後才會用新版", "重新開啟",
  // Screenshots marked optional, asked for by the owner on 2026-12-07.
  "畫面截圖（選填）",
  // Optional description and email fields, approved by the owner on 2026-12-07.
  "問題說明（選填，簡單描述問題）", "你的 email（選填，修好會通知）",
];
const approved = (p) => prototype.includes(p) || laterPrototypes.includes(p) || APPROVED_ADDITIONS.some((a) => a.includes(p));

// Every run of CJK text on the page must be prototype text or an approved addition.
test("every Chinese string on the page is approved text", () => {
  const runs = page.match(/[　-鿿＀-￯][^"'<>\n`]*/g) || [];
  const pieces = runs.flatMap((r) => r.split(/\s*"\s*\+\s*n\s*\+\s*"\s*/)).map((r) => r.trim()).filter((r) => /[一-鿿]/.test(r));
  assert.ok(pieces.length > 20, `found only ${pieces.length} strings`);
  const missing = pieces.filter((p) => !approved(p));
  assert.deepEqual(missing, []);
});

test("the page CSS is the prototype CSS", () => {
  // The page leaves out the prototype's web-font import: the local page loads nothing from outside.
  const css = (html) => html.match(/<style>([\s\S]*?)<\/style>/)[1]
    .split("\n").filter((l) => !l.trim().startsWith("@import")).join("\n").trim();
  assert.equal(css(page), css(prototype));
});

test("every zh key also has an English string", () => {
  const block = (lang) => page.match(new RegExp(`\\n  ${lang}: \\{([\\s\\S]*?)\\n  \\},`))[1];
  const keys = (b) => [...b.matchAll(/^\s{4}(\w+):/gm)].map((m) => m[1]);
  const en = new Set(keys(block("en")));
  for (const k of keys(block("zh"))) assert.ok(en.has(k), k);
});

test("every Chinese string on the sign-in page is approved text", () => {
  const src = fs.readFileSync(path.join(ROOT, "src/pages.js"), "utf8");
  const pieces = (src.match(/"([^"]*[\u4e00-\u9fff][^"]*)"/g) || []).map((q) => q.slice(1, -1));
  assert.equal(pieces.length, 4);
  assert.deepEqual(pieces.filter((p) => !APPROVED_ADDITIONS.includes(p)), []);
});
