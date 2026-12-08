// The extension's icons, from the app's: `pnpm icons` renders data/icons' SVG into
// public/icon/<size>.png, which WXT puts in the manifest. Chromium renders it, as
// ImageMagick's own SVG renderer drops the gradient.
const fs = require("node:fs");
const path = require("node:path");
const { chromium } = require("@playwright/test");

const SVG = path.join(__dirname, "../../data/icons/com.hawwwran.tasket.svg");
const OUT = path.join(__dirname, "../public/icon");
const SIZES = [16, 32, 48, 128];

(async () => {
  const svg = fs.readFileSync(SVG).toString("base64");
  fs.mkdirSync(OUT, { recursive: true });
  const browser = await chromium.launch({ channel: "chromium" });
  for (const size of SIZES) {
    const page = await browser.newPage({ viewport: { width: size, height: size } });
    await page.setContent(
      `<body style="margin:0;background:transparent"><img style="display:block" ` +
        `width="${size}" height="${size}" src="data:image/svg+xml;base64,${svg}"></body>`,
    );
    await page.waitForFunction(() => document.images[0].complete);
    await page.screenshot({
      path: path.join(OUT, `${size}.png`),
      omitBackground: true,
      clip: { x: 0, y: 0, width: size, height: size },
    });
    await page.close();
  }
  await browser.close();
})();
