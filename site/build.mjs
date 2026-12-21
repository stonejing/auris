// Puts together what Cloudflare Pages serves at auris.stonejing.com: the landing page (public/)
// at the root and the web app (web/dist-cloud, from `npm run build:cloud`) under /app/.
//   node site/build.mjs        → site/dist
import { cpSync, existsSync, rmSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, "dist");
const app = join(here, "..", "web", "dist-cloud");

if (!existsSync(join(app, "index.html"))) {
  console.error("web/dist-cloud is missing: run `npm run build:cloud` in web/ first");
  process.exit(1);
}
rmSync(out, { recursive: true, force: true });
cpSync(join(here, "public"), out, { recursive: true });
cpSync(app, join(out, "app"), { recursive: true });
console.log(`built ${out}`);
