// Bundles src/ into dist/, next to the HTML and CSS Tauri serves.
// `--watch` rebuilds on every change, for `cargo tauri dev`.
import * as esbuild from "esbuild";
import { buildPlugins } from "./build-plugins.mjs";
import { copyFileSync, cpSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";

await buildPlugins([], process.argv.includes("--watch"));

const diagrams = new URL("dist/diagrams/", import.meta.url);
mkdirSync(diagrams, { recursive: true });
for (const file of ["index.html", "renderer.js"]) {
  copyFileSync(new URL(`../diagrams/assets/${file}`, import.meta.url), new URL(file, diagrams));
}
const diagramBuild = await esbuild.build({
  absWorkingDir: import.meta.dirname,
  entryPoints: ["../diagrams/engine.js"],
  outfile: "dist/diagrams/mermaid.min.js",
  nodePaths: ["node_modules"],
  bundle: true,
  minify: true,
  format: "iife",
  target: ["safari16", "chrome100"],
  legalComments: "none",
  metafile: true,
});
copyFileSync(new URL("node_modules/mermaid/LICENSE", import.meta.url), new URL("MERMAID-LICENSE", diagrams));
const diagramPackages = new Set(
  Object.keys(diagramBuild.metafile.inputs).flatMap(path => path.match(/^node_modules\/(?:@[^/]+\/)?[^/]+/) ?? []),
);
const diagramLicenses = [...diagramPackages].sort().map(path => {
  const folder = new URL(`${path}/`, import.meta.url);
  const info = JSON.parse(readFileSync(new URL("package.json", folder), "utf8"));
  const files = readdirSync(folder).filter(name => /^(licen[sc]e|copying|notice)(\.|$|-)/i.test(name));
  return `${info.name}@${info.version} (${info.license ?? ""})\n\n${files.map(name => readFileSync(new URL(name, folder), "utf8")).join("\n")}`;
});
writeFileSync(new URL("THIRD-PARTY-LICENSES.txt", diagrams), diagramLicenses.join("\n\n----------------\n\n"));

// Ghostty's terminal engine, loaded by terminals/termview.ts next to the bundle.
copyFileSync(
  new URL("ghostty/ghostty-vt.wasm", import.meta.url),
  new URL("dist/ghostty-vt.wasm", import.meta.url),
);

// The icons of the app `beep-web` installs as, those of the desktop app.
const icons = new URL("dist/icons/", import.meta.url);
mkdirSync(icons, { recursive: true });
for (const [file, size] of [["128x128@2x.png", 256], ["icon.png", 512]]) {
  copyFileSync(new URL(`src-tauri/icons/${file}`, import.meta.url), new URL(`${size}.png`, icons));
}

// Chunks from earlier builds, named by their hash, would ship with the app.
const dist = new URL("dist/", import.meta.url);
for (const f of readdirSync(dist)) if (/-[A-Z0-9]{8}\.js$/.test(f)) rmSync(new URL(f, dist));

const pdf = new URL("node_modules/pdfjs-dist/", import.meta.url);
const pdfAssets = new URL("pdfjs/", dist);
mkdirSync(pdfAssets, { recursive: true });
copyFileSync(new URL("legacy/build/pdf.worker.min.mjs", pdf), new URL("pdf-worker.js", pdfAssets));
for (const dir of ["cmaps", "iccs", "standard_fonts", "wasm"]) {
  cpSync(new URL(dir, pdf), new URL(dir, pdfAssets), { recursive: true });
}

const options = {
  absWorkingDir: import.meta.dirname,
  // One bundle per window, named for the HTML page that loads it.
  entryPoints: {
    app: "src/shell/bar/app.ts",
    center: "src/shell/center/center.ts",
    voice: "src/shell/voice/window.tsx",
    // The pages `beep-web` serves to a browser.
    bridge: "src/web/bridge.ts",
    login: "src/web/login.tsx",
  },
  outdir: "dist",
  // Painted scenes kept as SVG files are bundled as their text.
  loader: { ".svg": "text" },
  bundle: true,
  format: "esm",
  target: "safari16",
  // three.js, xterm.js and other modules a window needs only on use load in their own chunks.
  splitting: true,
  logLevel: "warning",
  // Minified outside watch mode: less to load and parse when a window opens. Functions keep
  // their names, for stack traces in logs.
  minify: !process.argv.includes("--watch"),
  keepNames: true,
  // React's development build validates and times every render; ship the production one.
  define: { "process.env.NODE_ENV": process.argv.includes("--watch") ? '"development"' : '"production"' },
};

// The service worker the pages' notifications show through: one file at the root, which shares
// no chunk with them, as a browser loads it as a classic script.
await esbuild.build({ ...options, entryPoints: { sw: "src/web/sw.ts" }, splitting: false });

if (process.argv.includes("--watch")) {
  const ctx = await esbuild.context(options);
  await ctx.watch();
} else {
  await esbuild.build(options);
}
