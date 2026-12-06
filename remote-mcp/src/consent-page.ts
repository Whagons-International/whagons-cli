import { randomHex } from "./crypto.js";

// Official Whagons SVG mark (from public/whagons.svg)
export const WHAGONS_SVG_LOGO = `<svg role="img" aria-label="Whagons" viewBox="0 0 1000 500" fill="none" xmlns="http://www.w3.org/2000/svg" preserveAspectRatio="xMidYMid meet" width="76" height="38">
  <g fill="#D32F55">
    <path d="M276.2,424.3c-46.5,0-92.9-17.5-128.4-52.2L25.5,251.5c44.6-43.9,117.1-43.9,161.7,0l41.3,40.7c26.2,25.8,68.8,25.8,94.9,0l186.6-183.6c44.6-43.9,117.1-43.9,161.7,0l-267.4,263.3c-35.3,34.9-81.8,52.4-128.3,52.4Z"/>
    <path d="M578.8,424.3c-46.5,0-92.9-17.5-128.4-52.2l-28.9-28.4,80.9-79.7,28.9,28.4c26.2,25.8,68.8,25.8,94.9,0l186.4-183.8c44.6-43.9,117.1-43.9,161.7,0l-267.4,263.3c-35.3,34.9-81.8,52.4-128.3,52.4Z"/>
  </g>
</svg>`;

export function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function securityHeaders(cspNonce?: string): Record<string, string> {
  const scriptSrc = cspNonce ? `'nonce-${cspNonce}'` : "'none'";
  return {
    "Content-Type": "text/html; charset=utf-8",
    "Cache-Control": "no-store, max-age=0",
    Pragma: "no-cache",
    "X-Frame-Options": "DENY",
    "X-Content-Type-Options": "nosniff",
    "Referrer-Policy": "no-referrer",
    "Content-Security-Policy": [
      "default-src 'none'",
      "style-src 'unsafe-inline'",
      `script-src ${scriptSrc}`,
      "connect-src 'self'",
      "img-src 'self' data:",
      "frame-ancestors 'none'",
      "base-uri 'none'",
      "form-action 'none'",
    ].join("; "),
  };
}

export interface ConsentPageParams {
  txId: string;
  clientName: string;
  userCode: string;
  verificationUriComplete: string;
  scope: string;
  intervalSeconds: number;
  environmentLabel: string;
}

export function renderConsentPage(params: ConsentPageParams): Response {
  const nonce = randomHex(16);
  const safeClient = escapeHtml(params.clientName);
  const safeCode = escapeHtml(params.userCode);
  const safeUrl = escapeHtml(params.verificationUriComplete);
  const safeScope = escapeHtml(params.scope);
  const safeEnv = escapeHtml(params.environmentLabel);
  const safeTxQuery = JSON.stringify(encodeURIComponent(params.txId));
  const safeCodeJson = JSON.stringify(params.userCode);
  const initialIntervalMs = Math.max(2, params.intervalSeconds) * 1000;

  const html = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>Connect ${safeClient} to Whagons</title>
  <style>
    :root {
      color-scheme: light;
      --bg: #f8fafc;
      --card: #ffffff;
      --border: #e2e8f0;
      --text: #0f172a;
      --muted: #475569;
      --accent: #d32f55;
      --accent-hover: #b82246;
      --code-bg: #fff1f2;
      --code-border: #fecdd3;
      --ok: #15803d;
      --err: #b91c1c;
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      min-height: 100vh;
      display: flex;
      align-items: center;
      justify-content: center;
      padding: 24px;
      background: var(--bg);
      color: var(--text);
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, sans-serif;
      line-height: 1.5;
    }
    .card {
      width: 100%;
      max-width: 460px;
      background: var(--card);
      border: 1px solid var(--border);
      border-radius: 16px;
      padding: 32px;
      box-shadow: 0 10px 30px rgba(15, 23, 42, 0.06);
    }
    .header {
      display: flex;
      align-items: center;
      justify-content: space-between;
      margin-bottom: 20px;
    }
    .badge {
      font-size: 11px;
      font-weight: 600;
      text-transform: uppercase;
      letter-spacing: 0.06em;
      padding: 4px 10px;
      border-radius: 999px;
      background: #f1f5f9;
      color: var(--muted);
      border: 1px solid var(--border);
    }
    h1 {
      margin: 0 0 8px;
      font-size: 20px;
      font-weight: 700;
      letter-spacing: -0.01em;
    }
    p {
      margin: 0 0 16px;
      color: var(--muted);
      font-size: 14px;
    }
    .code-box {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 12px;
      padding: 16px 20px;
      margin: 20px 0;
      background: var(--code-bg);
      border: 1px solid var(--code-border);
      border-radius: 12px;
    }
    .code-value {
      font-family: ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace;
      font-size: 26px;
      font-weight: 700;
      letter-spacing: 0.14em;
      color: var(--text);
    }
    .copy-btn {
      background: #ffffff;
      border: 1px solid var(--border);
      border-radius: 8px;
      padding: 8px 12px;
      font-size: 13px;
      font-weight: 600;
      color: var(--text);
      cursor: pointer;
    }
    .copy-btn:hover { background: #f8fafc; }
    .primary-btn {
      display: block;
      width: 100%;
      text-align: center;
      text-decoration: none;
      background: var(--accent);
      color: #ffffff;
      font-weight: 600;
      font-size: 15px;
      padding: 13px 18px;
      border-radius: 10px;
      transition: background 0.15s ease;
    }
    .primary-btn:hover { background: var(--accent-hover); }
    .meta {
      margin-top: 16px;
      padding-top: 16px;
      border-top: 1px solid var(--border);
      font-size: 12px;
      color: var(--muted);
    }
    .status {
      margin-top: 18px;
      padding: 12px 14px;
      border-radius: 10px;
      background: #f8fafc;
      border: 1px solid var(--border);
      font-size: 13px;
      color: var(--muted);
      display: flex;
      align-items: center;
      gap: 10px;
    }
    .status.approved { color: var(--ok); border-color: #bbf7d0; background: #f0fdf4; }
    .status.error { color: var(--err); border-color: #fecaca; background: #fef2f2; }
    .spinner {
      width: 14px;
      height: 14px;
      border: 2px solid #cbd5e1;
      border-top-color: var(--accent);
      border-radius: 50%;
      animation: spin 0.9s linear infinite;
      flex: none;
    }
    @keyframes spin { to { transform: rotate(360deg); } }
  </style>
</head>
<body>
  <main class="card">
    <div class="header">
      ${WHAGONS_SVG_LOGO}
      <span class="badge">${safeEnv}</span>
    </div>
    <h1>Connect ${safeClient} to Whagons</h1>
    <p>Confirm the code below in your Whagons workspace to authorize <strong>${safeClient}</strong> to act on your behalf with your permissions.</p>

    <div class="code-box">
      <span class="code-value" id="user-code">${safeCode}</span>
      <button type="button" class="copy-btn" id="copy-btn">Copy</button>
    </div>

    <a class="primary-btn" id="approve-link" href="${safeUrl}" target="_blank" rel="noopener noreferrer">
      Approve in Whagons &rarr;
    </a>

    <div class="status" id="status-box" role="status" aria-live="polite">
      <span class="spinner" id="spinner"></span>
      <span id="status-text">Waiting for approval in Whagons&hellip;</span>
    </div>

    <div class="meta">
      <div><strong>Requested scopes:</strong> ${safeScope}</div>
      <div>You can revoke this connection at any time in Whagons Settings.</div>
    </div>
  </main>

  <script nonce="${nonce}">
    (function () {
      var tx = ${safeTxQuery};
      var code = ${safeCodeJson};
      var intervalMs = ${initialIntervalMs};
      var statusBox = document.getElementById("status-box");
      var statusText = document.getElementById("status-text");
      var spinner = document.getElementById("spinner");
      var copyBtn = document.getElementById("copy-btn");

      if (copyBtn && navigator.clipboard) {
        copyBtn.addEventListener("click", function () {
          navigator.clipboard.writeText(code).then(function () {
            copyBtn.textContent = "Copied";
            setTimeout(function () { copyBtn.textContent = "Copy"; }, 1800);
          }).catch(function () {});
        });
      }

      function setStatus(kind, message) {
        statusBox.className = "status" + (kind ? " " + kind : "");
        statusText.textContent = message;
        if (spinner && kind) {
          spinner.style.display = "none";
        }
      }

      function poll() {
        fetch("/oauth/authorize/status?tx=" + tx, {
          method: "GET",
          credentials: "same-origin",
          headers: { "Accept": "application/json" }
        })
        .then(function (resp) { return resp.json(); })
        .then(function (data) {
          if (data && data.status === "approved" && typeof data.redirectUrl === "string") {
            setStatus("approved", "Approved! Redirecting back to client...");
            window.location.assign(data.redirectUrl);
            return;
          }
          if (data && data.status === "denied") {
            setStatus("error", "Authorization was denied in Whagons.");
            if (typeof data.redirectUrl === "string") {
              setTimeout(function () { window.location.assign(data.redirectUrl); }, 1200);
            }
            return;
          }
          if (data && data.status === "expired") {
            setStatus("error", "This authorization code expired. Close this tab and start again from your client.");
            return;
          }
          if (data && typeof data.interval === "number" && data.interval >= 2) {
            intervalMs = Math.min(15000, data.interval * 1000);
          }
          setTimeout(poll, intervalMs);
        })
        .catch(function () {
          setTimeout(poll, Math.min(15000, intervalMs + 2000));
        });
      }

      setTimeout(poll, intervalMs);
    })();
  </script>
</body>
</html>`;

  return new Response(html, {
    status: 200,
    headers: securityHeaders(nonce),
  });
}

export function renderErrorPage(
  title: string,
  message: string,
  status = 400,
): Response {
  const safeTitle = escapeHtml(title);
  const safeMessage = escapeHtml(message);
  const html = `<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1" />
  <title>${safeTitle} — Whagons MCP</title>
  <style>
    body {
      margin: 0;
      min-height: 100vh;
      display: flex;
      align-items: center;
      justify-content: center;
      padding: 24px;
      background: #f8fafc;
      color: #0f172a;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, sans-serif;
    }
    .card {
      max-width: 440px;
      width: 100%;
      background: #ffffff;
      border: 1px solid #e2e8f0;
      border-radius: 16px;
      padding: 28px;
    }
    h1 { margin: 16px 0 8px; font-size: 19px; color: #b91c1c; }
    p { margin: 0; font-size: 14px; color: #475569; line-height: 1.5; }
  </style>
</head>
<body>
  <main class="card">
    ${WHAGONS_SVG_LOGO}
    <h1>${safeTitle}</h1>
    <p>${safeMessage}</p>
  </main>
</body>
</html>`;

  return new Response(html, {
    status,
    headers: securityHeaders(),
  });
}
