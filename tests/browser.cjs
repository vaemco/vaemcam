"use strict";

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const repositoryRoot = path.resolve(__dirname, "..");

const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");

async function main() {
  const browser = await chromium.launch({
    headless: true,
    args: [
      "--use-fake-device-for-media-stream",
      "--use-fake-ui-for-media-stream",
    ],
  });
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    deviceScaleFactor: 1,
    isMobile: true,
    hasTouch: true,
  });
  await context.grantPermissions(["camera"], { origin: "https://localhost" });

  const page = await context.newPage();
  const root = path.join(repositoryRoot, "web");
  const pairCodes = [];
  let probeCount = 0;
  let paired = false;
  const pageErrors = [];
  const unexpectedRequests = [];
  page.on("pageerror", (error) => pageErrors.push(error.message));

  await page.route("**/*", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    if (url.origin !== "https://localhost") {
      unexpectedRequests.push(request.url());
      await route.abort();
      return;
    }

    if (url.pathname === "/pair" && request.method() === "POST") {
      const code = request.headers()["x-pair-code"] || "";
      pairCodes.push(code);
      paired = code === "2468013579";
      await route.fulfill({ status: paired ? 204 : 403, body: "" });
      return;
    }
    if (url.pathname === "/probe" && request.method() === "GET") {
      probeCount += 1;
      await route.fulfill({
        status: paired ? 200 : 403,
        contentType: "text/plain; charset=utf-8",
        body: paired
          ? "Selected USB interface 42 · simulated host response"
          : "Pair first",
      });
      return;
    }

    const assetByPath = {
      "/": "index.html",
      "/index.html": "index.html",
      "/style.css": "style.css",
      "/app.js": "app.js",
      "/connection.js": "connection.js",
    };
    const fileName = assetByPath[url.pathname];
    if (fileName) {
      const contentType = fileName.endsWith(".css")
        ? "text/css; charset=utf-8"
        : fileName.endsWith(".js")
          ? "text/javascript; charset=utf-8"
          : "text/html; charset=utf-8";
      await route.fulfill({
        status: 200,
        contentType,
        body: fs.readFileSync(path.join(root, fileName), "utf8"),
      });
      return;
    }
    if (url.pathname === "/favicon.ico") {
      await route.fulfill({ status: 204, body: "" });
      return;
    }
    unexpectedRequests.push(request.url());
    await route.abort();
  });

  try {
    await page.goto("https://localhost/", { waitUntil: "networkidle" });
    assert.match(await page.title(), /Camera diagnostics/);
    assert.equal(
      await page
        .locator("#connection")
        .getByRole("heading", { name: "Windows connection" })
        .count(),
      1,
    );

    const mobileLayout = await page.evaluate(() => ({
      viewportWidth: document.documentElement.clientWidth,
      documentWidth: document.documentElement.scrollWidth,
      cameraCardWidth: document
        .querySelector(".camera-card")
        .getBoundingClientRect().width,
    }));
    assert.ok(
      mobileLayout.documentWidth <= mobileLayout.viewportWidth,
      `Mobile page overflows horizontally: ${JSON.stringify(mobileLayout)}`,
    );
    assert.ok(
      mobileLayout.cameraCardWidth <= mobileLayout.viewportWidth,
      `Camera card exceeds viewport: ${JSON.stringify(mobileLayout)}`,
    );

    await page.getByRole("button", { name: /Start camera/ }).click();
    await page
      .getByText(
        "Camera is active. Values shown as actual come from the live track.",
      )
      .waitFor();
    assert.equal(await page.locator("#stop-button").isDisabled(), false);
    assert.match(await page.locator("#metric-size").innerText(), /^\d+ × \d+$/);
    const settingsText = await page.locator("#settings-json").textContent();
    assert.ok(
      settingsText && settingsText.trim().startsWith("{"),
      `Live track settings were not reported: ${settingsText}`,
    );
    const trackSettings = JSON.parse(settingsText);
    assert.ok(
      trackSettings.width > 0 && trackSettings.height > 0,
      "Track settings must report negotiated dimensions.",
    );
    await page
      .getByText(/Preview measured [0-9.]+ fps/)
      .waitFor({ timeout: 10000 });

    await page
      .getByText("Reported track capabilities", { exact: true })
      .click();
    const capabilityJson = await page
      .locator("#controls-list details pre")
      .innerText();
    assert.doesNotThrow(
      () => JSON.parse(capabilityJson),
      "The capability report must contain valid JSON.",
    );
    assert.equal(
      (await page.locator("#api-checks .api-row").count()) >= 8,
      true,
      "Expected camera, WebRTC, WebCodecs, wake-lock, and secure-context checks.",
    );
    assert.equal(
      await page
        .locator("#api-checks .api-row")
        .filter({ hasText: "WebRTC H.264" })
        .count(),
      1,
    );
    assert.equal(
      await page
        .locator("#api-checks .api-row")
        .filter({ hasText: "WebCodecs AVC configuration" })
        .count(),
      1,
    );

    await page.locator("#pair-code").fill("2468013579");
    await page.locator("#pair").click();
    await page
      .getByText(/Selected USB interface 42 · simulated host response/)
      .waitFor();
    assert.deepEqual(pairCodes, ["2468013579"]);
    assert.equal(
      await page.locator("#pair-code").inputValue(),
      "",
      "Pair code should be cleared after submission.",
    );
    assert.equal(
      probeCount,
      5,
      "Pairing should run five simulated HTTPS probes.",
    );
    assert.match(
      await page.locator("#result").innerText(),
      /Median HTTPS round trip .* ms over 5 requests/,
    );

    await page.getByRole("button", { name: "Stop" }).click();
    assert.equal(
      await page.locator("#camera-status").innerText(),
      "CAMERA OFF",
    );
    assert.equal(await page.locator("#stop-button").isDisabled(), true);
    assert.equal(await page.locator("#start-button").isDisabled(), false);
    assert.deepEqual(
      unexpectedRequests,
      [],
      `Unexpected network requests: ${unexpectedRequests.join(", ")}`,
    );
    assert.deepEqual(pageErrors, [], `Page errors: ${pageErrors.join("; ")}`);

    process.stdout.write(
      "Browser checks passed: mobile layout, fake camera start/stop, track settings/capabilities, API report, simulated pairing and five probes.\n",
    );
  } finally {
    await context.close();
    await browser.close();
  }
}

main().catch((error) => {
  process.stderr.write(`${error.stack || error}\n`);
  process.exitCode = 1;
});
