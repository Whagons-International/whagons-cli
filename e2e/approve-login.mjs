// Drives the browser half of `whagons auth login`: sign in, pick the tenant,
// then approve (or deny) the CLI login. Used by live.sh.
//
//   node approve-login.mjs <verificationUriComplete> [tenant] [approve|deny|preview]
//
// Env: E2E_EMAIL, E2E_PASSWORD (a Firebase email/password user),
// SCREENSHOT_DIR (default ./shots), VIDEO_DIR (record a video when set).
import { chromium } from "playwright";

const [url, tenant = "whagons", decision = "approve"] = process.argv.slice(2);
if (!url) {
  console.error("usage: node approve-login.mjs <verificationUriComplete> [tenant] [approve|deny]");
  process.exit(2);
}
const email = process.env.E2E_EMAIL;
const password = process.env.E2E_PASSWORD;
const shots = process.env.SCREENSHOT_DIR || new URL("./shots", import.meta.url).pathname;

const browser = await chromium.launch({ headless: true });
const videoDir = process.env.VIDEO_DIR;
const context = await browser.newContext({
  viewport: { width: 1280, height: 860 },
  locale: "es-ES",
  ...(videoDir ? { recordVideo: { dir: videoDir, size: { width: 1280, height: 860 } } } : {}),
});
const page = await context.newPage();
const log = (...args) => console.error("[e2e]", ...args);
let step = 0;
const snap = async (name) => {
  step += 1;
  await page.screenshot({ path: `${shots}/${String(step).padStart(2, "0")}-${name}.png`, fullPage: true }).catch(() => {});
};

try {
  log("open", url);
  await page.goto(url, { waitUntil: "domcontentloaded" });
  await page.waitForTimeout(2500);
  await snap("landing");

  // The app shows a splash while it boots; wait for the sign-in form or the
  // approval page, then sign in if needed.
  const emailInput = page.locator("#signin-email");
  const approvalReady = page.getByRole("button", { name: /^(continue|continuar|approve|aprobar)$/i }).first();
  await emailInput.or(approvalReady).first().waitFor({ state: "visible", timeout: 90000 });
  if (await emailInput.isVisible()) {
    if (!email || !password) throw new Error("E2E_EMAIL/E2E_PASSWORD required to sign in");
    log("signing in as", email);
    await emailInput.fill(email);
    await page.locator("#signin-password").fill(password);
    await snap("signin-filled");
    await page.locator('[data-testid="signin-button"]').click();
  }

  // Landlord host: choose the tenant, then continue to the tenant host.
  await page.waitForURL(/\/cli\/authorize/, { timeout: 60000 });
  await page.waitForTimeout(2000);
  await snap("authorize");
  const tenantChoice = page.getByRole("radio", { name: new RegExp(tenant, "i") })
    .or(page.getByRole("button", { name: new RegExp(`^${tenant}`, "i") }))
    .or(page.getByRole("option", { name: new RegExp(tenant, "i") }));
  if (await tenantChoice.first().isVisible({ timeout: 5000 }).catch(() => false)) {
    log("choosing tenant", tenant);
    await tenantChoice.first().click();
  }
  const cont = page.getByRole("button", { name: /continue|continuar/i });
  if (await cont.first().isVisible({ timeout: 5000 }).catch(() => false)) {
    await cont.first().click();
    // The approval step may load on the tenant host (session handoff) or in
    // place; either way the Approve button appears.
    await page.getByRole("button", { name: /^(approve|aprobar)$/i }).first().waitFor({ state: "visible", timeout: 90000 });
    await page.waitForTimeout(1500);
    await snap("tenant-authorize");
  }

  if (decision === "preview") {
    await page.getByRole("button", { name: /^(approve|aprobar)$/i }).first().waitFor({ state: "visible", timeout: 60000 });
    await snap("preview");
    console.log(JSON.stringify({ ok: true, decision, finalUrl: page.url() }));
  } else {
    await decide();
  }
} catch (error) {
  await snap("error");
  log("failed:", error.message);
  console.log(JSON.stringify({ ok: false, error: error.message, finalUrl: page.url() }));
  process.exitCode = 1;
} finally {
  // Closing the context also finishes the video file.
  await context.close();
  await browser.close();
}

// Tenant host: approve or deny.
async function decide() {
  const action = decision === "deny"
    ? page.getByRole("button", { name: /^(deny|denegar|rechazar)$/i })
    : page.getByRole("button", { name: /^(approve|aprobar|autorizar)$/i });
  await action.first().waitFor({ state: "visible", timeout: 60000 });
  await snap("before-decision");
  await action.first().click();
  const done = decision === "deny" ? /denied|denegad|rechazad/i : /approved|aprobad|autorizad|return to your terminal|vuelve a tu terminal/i;
  await page.getByText(done).first().waitFor({ state: "visible", timeout: 60000 });
  await snap("after-decision");
  log("done:", decision);
  console.log(JSON.stringify({ ok: true, decision, finalUrl: page.url() }));
}
