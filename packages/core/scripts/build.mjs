#!/usr/bin/env node
// Builds @f-office/core: the f-office-wasm module with the profile wasm-release, its glue from
// wasm-bindgen 0.2.130, the module optimized by wasm-opt of Binaryen version_133, then the
// TypeScript wrapper. It fails when a tool is missing or of another version, when the cargo
// build or a tool fails, and when the module that it made is not optimized: it never falls back
// to another profile, another file or an unoptimized module, and no variable of the environment
// changes the profile or the flags of the build. It writes the module into a new staging folder
// in dist/, records the commit, the tools and the SHA-256 of the .wasm and .js in its
// build.json, checks them, and only then puts the folder in the place of dist/wasm.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import {
  chmodSync,
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const pkgDir = path.resolve(scriptsDir, "..");
const repoDir = path.resolve(pkgDir, "..", "..");
const distDir = path.join(pkgDir, "dist");
const distWasmDir = path.join(distDir, "wasm");

/** The pins of the module's build; the wasm-bindgen CLI must match the crate's pin. */
const WASM_BINDGEN_VERSION = "0.2.130";
const BINARYEN_VERSION = "version_133";
const PROFILE = "wasm-release";
const RUSTFLAGS = "-C target-feature=+simd128";
const WASM_OPT_FLAGS = [
  "-Oz",
  "--enable-simd",
  "--enable-bulk-memory",
  "--enable-nontrapping-float-to-int",
  "--enable-sign-ext",
  "--enable-mutable-globals",
  "--enable-reference-types",
  "--enable-multivalue",
  "--strip-debug",
  "--strip-producers",
];
const NAME = "f_office_wasm";

/** A failure of the build, which stops it after its staging folder is removed. */
class BuildError extends Error {}

function fail(message) {
  throw new BuildError(message);
}

function run(cmd, args, opts = {}) {
  try {
    execFileSync(cmd, args, { stdio: "inherit", cwd: repoDir, ...opts });
  } catch (error) {
    fail(`${path.basename(cmd)} ${args[0] ?? ""} failed: ${error.message}`);
  }
}

/** The first line that `tool --version` prints, or null when it does not run. */
function versionOf(tool) {
  try {
    return execFileSync(tool, ["--version"], {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "ignore"],
    })
      .split("\n")[0]
      .trim();
  } catch {
    return null;
  }
}

/** The first of `candidates` whose version `accepts`; the build fails without one. */
function pinnedTool(candidates, accepts, what) {
  for (const candidate of candidates) {
    const version = versionOf(candidate);
    if (version !== null && accepts(version)) {
      return candidate;
    }
  }
  return fail(`no ${what} on the PATH or in ${candidates.slice(1).join(", ")}`);
}

/** The bytes and SHA-256 of `file`. */
function digestOf(file) {
  const bytes = readFileSync(file);
  return { bytes: bytes.length, sha256: createHash("sha256").update(bytes).digest("hex") };
}

/** The commit of the checkout and whether it has changes to tracked files. */
function sourceOf() {
  const git = (args) =>
    execFileSync("git", ["-C", repoDir, ...args], { encoding: "utf8" }).trim();
  try {
    return {
      commit: git(["rev-parse", "HEAD"]),
      dirty: git(["status", "--porcelain", "--untracked-files=no"]) !== "",
    };
  } catch (error) {
    return fail(`the build needs the git checkout of its source: ${error.message}`);
  }
}

function main() {
  const targetDir = process.env.CARGO_TARGET_DIR
    ? path.resolve(repoDir, process.env.CARGO_TARGET_DIR)
    : path.join(repoDir, "target");
  const wasmBindgen = pinnedTool(
    ["wasm-bindgen", path.join(targetDir, "tools", "bin", "wasm-bindgen")],
    (version) => version === `wasm-bindgen ${WASM_BINDGEN_VERSION}`,
    `wasm-bindgen ${WASM_BINDGEN_VERSION} (cargo install wasm-bindgen-cli --version ${WASM_BINDGEN_VERSION} --locked)`,
  );
  const wasmOpt = pinnedTool(
    ["wasm-opt", path.join(targetDir, "tools", `binaryen-${BINARYEN_VERSION}`, "bin", "wasm-opt")],
    (version) => version.includes(`(${BINARYEN_VERSION})`),
    `wasm-opt of Binaryen ${BINARYEN_VERSION}`,
  );

  // The flags and the profile are this script's own: no variable of the caller's environment adds
  // a flag or changes a setting of the profile.
  const env = { ...process.env, RUSTFLAGS };
  delete env.CARGO_ENCODED_RUSTFLAGS;
  for (const variable of Object.keys(env)) {
    if (variable.startsWith("CARGO_PROFILE_WASM_RELEASE_")) {
      delete env[variable];
    }
  }
  console.log(`Building f-office-wasm (profile=${PROFILE})...`);
  run(
    "cargo",
    ["build", "--profile", PROFILE, "--target", "wasm32-unknown-unknown", "-p", "f-office-wasm"],
    { env },
  );
  const builtWasm = path.join(targetDir, "wasm32-unknown-unknown", PROFILE, `${NAME}.wasm`);
  if (!existsSync(builtWasm)) {
    fail(`cargo wrote no ${builtWasm}`);
  }

  mkdirSync(distDir, { recursive: true });
  const stage = mkdtempSync(path.join(distDir, ".wasm-stage-"));
  chmodSync(stage, 0o755);
  try {
    console.log("Running wasm-bindgen...");
    run(wasmBindgen, ["--target", "web", "--out-dir", stage, "--out-name", NAME, builtWasm]);
    const wasm = path.join(stage, `${NAME}_bg.wasm`);
    const js = path.join(stage, `${NAME}.js`);
    const beforeBytes = statSync(wasm).size;

    console.log(`Optimizing WASM with ${wasmOpt} -Oz...`);
    run(wasmOpt, [...WASM_OPT_FLAGS, wasm, "-o", `${wasm}.optimized`]);
    renameSync(`${wasm}.optimized`, wasm);
    const afterBytes = statSync(wasm).size;
    console.log(
      `WASM size: ${(beforeBytes / 1048576).toFixed(2)} MiB -> ${(afterBytes / 1048576).toFixed(2)} MiB`,
    );
    // wasm-opt's --strip-producers leaves no producers section, which every module that
    // rustc and wasm-bindgen write holds: the module that ships is the optimized one.
    const compiled = new WebAssembly.Module(readFileSync(wasm));
    if (WebAssembly.Module.customSections(compiled, "producers").length !== 0) {
      fail(`${wasm} still holds its producers section: wasm-opt did not optimize it`);
    }

    const record = {
      ...sourceOf(),
      preview: false,
      optimized: true,
      package: "f-office-wasm",
      profile: PROFILE,
      rustflags: RUSTFLAGS,
      wasm_bindgen: WASM_BINDGEN_VERSION,
      wasm_opt: BINARYEN_VERSION,
      wasm_opt_flags: WASM_OPT_FLAGS.join(" "),
      files: { [path.basename(wasm)]: digestOf(wasm), [path.basename(js)]: digestOf(js) },
    };
    writeFileSync(path.join(stage, "build.json"), `${JSON.stringify(record)}\n`);
    const written = JSON.parse(readFileSync(path.join(stage, "build.json"), "utf8"));
    for (const [file, digest] of Object.entries(written.files)) {
      const now = digestOf(path.join(stage, file));
      if (now.sha256 !== digest.sha256 || now.bytes !== digest.bytes) {
        fail(`${file} differs from its record in build.json`);
      }
    }

    // Only a complete folder takes the place of dist/wasm.
    if (existsSync(distWasmDir)) {
      const old = mkdtempSync(path.join(distDir, ".wasm-old-"));
      renameSync(distWasmDir, path.join(old, "wasm"));
      renameSync(stage, distWasmDir);
      rmSync(old, { recursive: true, force: true });
    } else {
      renameSync(stage, distWasmDir);
    }
  } finally {
    rmSync(stage, { recursive: true, force: true });
  }

  console.log("Compiling TypeScript wrapper...");
  run("npx", ["tsc", "-p", path.join(pkgDir, "tsconfig.json")], { cwd: pkgDir });

  // The instructions and the tool list of `foffice mcp`, whose base tools `callTool` runs.
  copyFileSync(
    path.join(repoDir, "docs", "surface", "foffice-mcp.json"),
    path.join(pkgDir, "dist", "foffice-mcp.json"),
  );

  for (const name of ["LICENSE", "NOTICE"]) {
    const src = path.join(repoDir, name);
    if (existsSync(src)) {
      copyFileSync(src, path.join(pkgDir, name));
    }
  }

  console.log("Build complete.");
}

try {
  main();
} catch (error) {
  if (!(error instanceof BuildError)) {
    throw error;
  }
  console.error(`build.mjs: ${error.message}`);
  process.exit(1);
}
