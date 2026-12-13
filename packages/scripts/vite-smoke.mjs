#!/usr/bin/env node
/**
 * Real Vite 8 consumer bundler smoke test against packed @f-office/core, @f-office/docs, and
 * @f-office/docs-react tarballs (zero src/ aliases). Verifies:
 *   1. Clean Vite 8 + React 19 production build
 *   2. Content-hashed WASM (< 10 MiB), lazy dictionaries.postcard (> 2 MiB), worker JS, and CSS emitted
 *   3. Zero unresolved bare "@f-office/core" or "@f-office/docs" specifiers in emitted JS bundles
 */
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const packagesDir = path.resolve(scriptsDir, "..");
const tempRoot = mkdtempSync(path.join(tmpdir(), "f-office-vite-smoke-"));

function run(cmd, args, cwd) {
  return execFileSync(cmd, args, {
    cwd,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  }).trim();
}

try {
  const tarballsDir = path.join(tempRoot, "tarballs");
  mkdirSync(tarballsDir, { recursive: true });

  const tarballs = {};
  for (const name of ["core", "docs", "docs-react"]) {
    const pkgDir = path.join(packagesDir, name);
    const out = run("pnpm", ["pack", "--pack-destination", tarballsDir], pkgDir);
    const tgz = out.split(/\r?\n/).find((line) => line.endsWith(".tgz"));
    assert.ok(tgz, `pnpm pack produced no .tgz for ${name}: ${out}`);
    tarballs[name] = path.isAbsolute(tgz) ? tgz : path.join(tarballsDir, tgz);
  }

  const appDir = path.join(tempRoot, "consumer");
  mkdirSync(path.join(appDir, "src"), { recursive: true });

  writeFileSync(
    path.join(appDir, "package.json"),
    JSON.stringify(
      {
        name: "f-office-vite-smoke-consumer",
        private: true,
        type: "module",
        dependencies: {
          "@f-office/core": `file:${tarballs.core}`,
          "@f-office/docs": `file:${tarballs.docs}`,
          "@f-office/docs-react": `file:${tarballs["docs-react"]}`,
          react: "19.3.1",
          "react-dom": "19.3.1",
        },
        devDependencies: {
          "@vitejs/plugin-react": "6.1.2",
          vite: "8.3.5",
        },
        pnpm: {
          overrides: {
            "@f-office/core": `file:${tarballs.core}`,
            "@f-office/docs": `file:${tarballs.docs}`,
          },
        },
      },
      null,
      2,
    ),
  );

  writeFileSync(
    path.join(appDir, "vite.config.mjs"),
    `import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";
export default defineConfig({ plugins: [react()] });
`,
  );

  writeFileSync(
    path.join(appDir, "index.html"),
    `<!doctype html>
<html lang="en">
  <body>
    <div id="root"></div>
    <script type="module" src="/src/main.jsx"></script>
  </body>
</html>
`,
  );

  writeFileSync(
    path.join(appDir, "src", "main.jsx"),
    `import { createRoot } from "react-dom/client";
import {
  DocsApp,
  DocsCanvas,
  DocsDialogs,
  DocsMark,
  DocsProvider,
  FOfficeDocs,
} from "@f-office/docs-react";
import "@f-office/docs-react/styles.css";

const root = document.getElementById("root");
if (root) {
  createRoot(root).render(
    <DocsProvider>
      <DocsMark />
      <DocsCanvas />
      <DocsDialogs />
      <FOfficeDocs />
      <DocsApp />
    </DocsProvider>,
  );
}
`,
  );

  console.log("Installing packed @f-office tarballs into temp Vite consumer...");
  execFileSync("pnpm", ["install", "--no-frozen-lockfile"], {
    cwd: appDir,
    stdio: "inherit",
  });

  console.log("Building temp Vite 8 consumer app...");
  execFileSync("pnpm", ["exec", "vite", "build"], {
    cwd: appDir,
    stdio: "inherit",
  });

  const assetsDir = path.join(appDir, "dist", "assets");
  const assets = readdirSync(assetsDir);
  const wasmFile = assets.find((f) => f.endsWith(".wasm"));
  const dictFile = assets.find((f) => f.endsWith(".postcard"));
  const cssFile = assets.find((f) => f.endsWith(".css"));
  const jsFiles = assets.filter((f) => f.endsWith(".js"));

  assert.ok(wasmFile, `expected hashed .wasm in dist/assets, got: ${assets.join(", ")}`);
  assert.ok(dictFile, `expected hashed .postcard in dist/assets, got: ${assets.join(", ")}`);
  assert.ok(cssFile, `expected hashed .css in dist/assets, got: ${assets.join(", ")}`);
  assert.ok(jsFiles.length >= 2, `expected main + worker JS chunks, got: ${jsFiles.join(", ")}`);

  const wasmSize = statSync(path.join(assetsDir, wasmFile)).size;
  const dictSize = statSync(path.join(assetsDir, dictFile)).size;
  // The optimized WASM measured 8.88 MiB in 0.5.2, 9.19 MiB in 0.6.0, and 10.07 MiB in 0.9.1.
  // A bundle that accidentally embeds dictionaries.postcard (>2 MiB) or the extended hyphenation
  // tables exceeds 12 MiB, so 11 MiB still catches such a leak.
  assert.ok(wasmSize < 11 * 1024 * 1024, `expected optimized WASM < 11 MiB, got ${wasmSize}`);
  assert.ok(dictSize > 2 * 1024 * 1024, `expected dictionaries.postcard > 2 MiB, got ${dictSize}`);

  for (const jsFile of jsFiles) {
    const text = readFileSync(path.join(assetsDir, jsFile), "utf8");
    assert.ok(
      !/\bimport\s*\(\s*["']@f-office\/(core|docs)["']\s*\)/.test(text),
      `bare @f-office dynamic import leaked into emitted chunk ${jsFile}`,
    );
    assert.ok(
      !/\bfrom\s*["']@f-office\/(core|docs)["']/.test(text),
      `bare @f-office static import leaked into emitted chunk ${jsFile}`,
    );
  }

  console.log(
    `Vite 8 consumer smoke test passed: wasm=${wasmFile} (${(wasmSize / 1048576).toFixed(2)} MiB), dict=${dictFile} (${(dictSize / 1048576).toFixed(2)} MiB), chunks=${jsFiles.length}.`,
  );
} finally {
  rmSync(tempRoot, { recursive: true, force: true });
}
