// The page the browser shows after signing in to a remote MCP server (text approved 2026-11-30).
const TEXT = {
  en: {
    okTitle: "Signed in",
    okBody: "You can close this page and go back to Claude.",
    failTitle: "Sign-in not completed",
    failBody: "Close this page and try again in Claude.",
  },
  zh: {
    okTitle: "授權完成",
    okBody: "可關閉此頁，回到 Claude",
    failTitle: "授權未完成",
    failBody: "請關閉此頁，回到 Claude 再試一次",
  },
};

export function callbackPage(ok, lang = "en") {
  const t = TEXT[lang] || TEXT.en;
  const title = ok ? t.okTitle : t.failTitle;
  const body = ok ? t.okBody : t.failBody;
  return `<!doctype html><html lang="${lang === "zh" ? "zh-Hant" : "en"}"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1"><title>${title}</title>
<style>body{margin:0;min-height:100vh;display:grid;place-items:center;background:#f3f5f8;color:#1b2230;
font-family:"Noto Sans TC","PingFang TC","Microsoft JhengHei",system-ui,sans-serif}
.card{background:#fff;border:1px solid #dde2ea;border-radius:12px;padding:32px 40px;text-align:center}
h1{margin:0 0 8px;font-size:22px}p{margin:0;color:#5d6779}
@media (prefers-color-scheme: dark){body{background:#12161d;color:#e6eaf1}.card{background:#1a2029;border-color:#2b3340}p{color:#9aa4b5}}</style>
</head><body><div class="card"><h1>${title}</h1><p>${body}</p></div></body></html>`;
}
