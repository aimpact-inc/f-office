#!/usr/bin/env node
import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, symlinkSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { deflateRawSync } from "node:zlib";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const pkgDir = path.resolve(scriptsDir, "..");
const repoDir = path.resolve(pkgDir, "..", "..");

// Link workspace @f-office/core into packages/docs/node_modules for local ESM resolution.
const scopeDir = path.join(pkgDir, "node_modules", "@f-office");
const coreLink = path.join(scopeDir, "core");
if (!existsSync(coreLink)) {
  mkdirSync(scopeDir, { recursive: true });
  symlinkSync(path.join(repoDir, "packages", "core"), coreLink, "dir");
}

const docsMod = await import(path.join(pkgDir, "dist", "index.js"));
const chromeMod = await import(path.join(pkgDir, "dist", "chrome.js"));
const hostMod = await import(path.join(pkgDir, "dist", "viewer", "host.js"));
const copyMod = await import(path.join(pkgDir, "dist", "viewer", "print-copies.js"));
const coreMod = await import(path.join(repoDir, "packages", "core", "dist", "node.js"));

const {
  FOfficeDocs,
  createFOfficeDocs,
  DOCS_TAG_NAME,
  FOfficeDocsElement,
  defineFOfficeDocsElement,
  fontFetcherToSource,
  compatifontCdnSource,
  DEFAULT_COMPATIFONT_CDN,
  WARM_FAMILIES,
  cdnFamilyFileUrls,
  fetchCdnFamilyFileUrls,
} = docsMod;

assert.equal(DOCS_TAG_NAME, "f-office-docs");
assert.equal(typeof FOfficeDocs, "function");
assert.equal(typeof createFOfficeDocs, "function");
assert.equal(typeof FOfficeDocsElement, "function");
assert.equal(typeof defineFOfficeDocsElement, "function");
assert.equal(typeof fontFetcherToSource, "function");
assert.equal(typeof compatifontCdnSource, "function");
assert.equal(DEFAULT_COMPATIFONT_CDN, "https://cdn.compatifont.com/v0.3.0");
assert.ok(Array.isArray(WARM_FAMILIES) && WARM_FAMILIES.includes("celeborn-cf"));
assert.equal(typeof fetchCdnFamilyFileUrls, "function");
assert.deepEqual(
  cdnFamilyFileUrls(
    {
      baseUrl: "https://fonts.example/v1/",
      families: [
        {
          slug: "celeborn-cf",
          familyName: "Celeborn CF",
          files: [
            { filename: "CelebornCF-Regular.ttf", sha256: "aa", weight: 400, style: "normal" },
            { filename: "CelebornCF-Bold.ttf", sha256: "bb", weight: 700, style: "normal" },
          ],
          compatibleWith: [],
          standsInFor: [],
        },
      ],
    },
    ["celeborn-cf", "missing-cf", "celeborn-cf"],
  ),
  [
    "https://fonts.example/v1/celeborn-cf/files/CelebornCF-Regular.ttf",
    "https://fonts.example/v1/celeborn-cf/files/CelebornCF-Bold.ttf",
  ],
);
assert.equal(typeof chromeMod.COMMANDS, "object");
assert.equal(typeof chromeMod.readZoom, "function");
assert.equal(typeof chromeMod.printTarget, "function");
assert.equal(chromeMod.CORE_MODULE_SPECIFIER, "@f-office/core");
assert.ok(
  existsSync(path.join(pkgDir, "dist", "dictionaries.postcard")),
  "expected dist/dictionaries.postcard in @f-office/docs",
);
const defaultDictUrl = chromeMod.defaultDictionariesUrl();
assert.ok(
  defaultDictUrl.endsWith("/dictionaries.postcard"),
  `unexpected default dictionaries URL: ${defaultDictUrl}`,
);

function crc32(buf) {
  let c = 0xffffffff;
  for (const byte of buf) {
    c ^= byte;
    for (let k = 0; k < 8; k++) {
      c = (c >>> 1) ^ (c & 1 ? 0xedb88320 : 0);
    }
  }
  return (c ^ 0xffffffff) >>> 0;
}

function makeZip(entries) {
  const locals = [];
  const centrals = [];
  let offset = 0;
  for (const [name, content] of entries) {
    const nameBuf = Buffer.from(name, "utf8");
    const raw = Buffer.from(content, "utf8");
    const comp = deflateRawSync(raw);
    const crc = crc32(raw);

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(8, 8);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(comp.length, 18);
    local.writeUInt32LE(raw.length, 22);
    local.writeUInt16LE(nameBuf.length, 26);
    locals.push(local, nameBuf, comp);

    const central = Buffer.alloc(46);
    central.writeUInt32LE(0x02014b50, 0);
    central.writeUInt16LE(20, 4);
    central.writeUInt16LE(20, 6);
    central.writeUInt16LE(8, 10);
    central.writeUInt32LE(crc, 16);
    central.writeUInt32LE(comp.length, 20);
    central.writeUInt32LE(raw.length, 24);
    central.writeUInt16LE(nameBuf.length, 28);
    central.writeUInt32LE(offset, 42);
    centrals.push(central, nameBuf);

    offset += local.length + nameBuf.length + comp.length;
  }
  const centralSize = centrals.reduce((sum, b) => sum + b.length, 0);
  const eocd = Buffer.alloc(22);
  eocd.writeUInt32LE(0x06054b50, 0);
  eocd.writeUInt16LE(entries.length, 8);
  eocd.writeUInt16LE(entries.length, 10);
  eocd.writeUInt32LE(centralSize, 12);
  eocd.writeUInt32LE(offset, 16);
  return new Uint8Array(Buffer.concat([...locals, ...centrals, eocd]));
}

const sampleDocx = makeZip([
  [
    "[Content_Types].xml",
    '<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>',
  ],
  [
    "_rels/.rels",
    '<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>',
  ],
  [
    "word/document.xml",
    '<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="32"/></w:rPr><w:t>Hello Unified Viewer</w:t></w:r></w:p></w:body></w:document>',
  ],
]);

// 1. Verify unified @f-office/core Session + Viewer Host pipeline end to end.
await coreMod.init();
const carlitoBytes = new Uint8Array(
  readFileSync(path.join(repoDir, "tests", "fonts", "Carlito-Regular.ttf")),
);

const posted = [];
const host = new hostMod.Host(
  async () => ({
    fontsNeeded: (docx, optionsJson) =>
      coreMod.Session.fontsNeeded(docx, optionsJson),
    session: () => new coreMod.Session(),
  }),
  (msg) => posted.push(msg),
  (run) => setTimeout(run, 0),
  async () => {
    throw new Error("no network fetch in smoke test");
  },
  new copyMod.CopyQueue(),
  0,
);

await host.handle({
  kind: "init",
  module: "@f-office/core",
  wasm: null,
  dictionaries: null,
});
assert.equal(posted.at(-1).kind, "ready");

// Verify fontFetcherToSource bridges FontFetcher onto FontSource.
const fontSource = fontFetcherToSource(async (family) =>
  family.toLowerCase() === "carlito" || family.toLowerCase() === "calibri"
    ? carlitoBytes
    : null,
);
await host.handle({ kind: "needs", docx: sampleDocx.buffer.slice(0), target: "word-win" });
const neededMsg = posted.at(-1);
assert.equal(neededMsg.kind, "needs", `unexpected reply: ${JSON.stringify(neededMsg)}`);
const buffers = await fontSource(neededMsg.needs);
assert.equal(buffers.length, 1);

await host.handle({
  kind: "open",
  docx: sampleDocx.buffer.slice(0),
  fonts: buffers,
  target: "word-win",
});
const openedMsg = posted.find((m) => m.kind === "opened");
assert.ok(openedMsg, "expected opened message from Rust Session");
assert.equal(openedMsg.pageCount, 1);

// Verify resize, frame, custom highlights, scroll-to-rect, find, and PDF export on Rust Session.
await host.handle({ kind: "resize", width: 800, height: 600, ratio: 3 });
await host.handle({
  kind: "highlights",
  items: [
    {
      id: "h1",
      page: 0,
      rects: [{ left: 72, top: 72, width: 100, height: 14 }],
      kind: "note",
      color: "rgba(59,130,246,0.3)",
    },
  ],
});
const frameMsg = posted.filter((m) => m.kind === "frame").at(-1);
assert.ok(frameMsg, "expected frame message");
assert.equal(frameMsg.frame.highlights.length, 1);
assert.equal(frameMsg.frame.highlights[0].id, "h1");

await host.handle({ kind: "scroll-rect", page: 0, rect: { left: 72, top: 72, width: 100, height: 14 }, block: "center" });
await host.handle({ kind: "find", query: "Unified" });
const foundFrame = posted.filter((m) => m.kind === "frame").at(-1);
assert.equal(foundFrame.frame.matches.length, 1);

await host.handle({ kind: "pdf" });
const pdfMsg = posted.filter((m) => m.kind === "pdf").at(-1);
assert.ok(pdfMsg, "expected pdf message");
const pdfHead = new TextDecoder().decode(new Uint8Array(pdfMsg.bytes).slice(0, 5));
assert.equal(pdfHead, "%PDF-");

// 2. Verify mobile vs desktop print-copy limit helper.
assert.equal(copyMod.printCopyLimit(390), copyMod.MOBILE_PRINT_COPY_LIMIT);
assert.equal(copyMod.printCopyLimit(1280), copyMod.PRINT_COPY_LIMIT);

// 3. Verify compatifontCdnSource resolves standsInFor (Symbol/Wingdings/Webdings -> Noto Symbols CF).
const fakeTtf = new Uint8Array([0, 1, 0, 0]);
const fakeCatalog = {
  version: "0.2.0",
  families: [
    {
      slug: "noto-symbols-cf",
      familyName: "Noto Symbols CF",
      version: "1.00.1",
      spdxLicense: "OFL-1.1",
      compatibleWith: [],
      standsInFor: ["Symbol", "Wingdings", "Wingdings 2", "Wingdings 3", "Webdings"],
      files: [
        {
          filename: "NotoSymbolsCF-Regular.ttf",
          subfamilyName: "Regular",
          fullName: "Noto Symbols CF Regular",
          postScriptName: "NotoSymbolsCF-Regular",
          weight: 400,
          style: "normal",
          sha256: "0000",
          bytes: fakeTtf.byteLength,
        },
      ],
    },
  ],
};
const requestedUrls = [];
const originalFetch = globalThis.fetch;
globalThis.fetch = async (input) => {
  const url = String(input);
  requestedUrls.push(url);
  if (url.endsWith("/catalog.json")) {
    return new Response(JSON.stringify(fakeCatalog), { status: 200 });
  }
  if (url.endsWith("/noto-symbols-cf/files/NotoSymbolsCF-Regular.ttf")) {
    return new Response(fakeTtf, { status: 200 });
  }
  return new Response("not found", { status: 404 });
};
try {
  const cdnSource = compatifontCdnSource("https://cdn.example.test/v0.2.0", false);
  // Works both via standsInFor ("Symbol" alone) and via tried ("Noto Symbols CF").
  const byAlias = await cdnSource([
    { family: "Symbol", tried: ["Symbol"], faces: ["regular"] },
  ]);
  assert.equal(byAlias.length, 1);
  const byFamilyName = await cdnSource([
    {
      family: "Wingdings",
      tried: ["Wingdings", "Noto Symbols CF"],
      faces: ["regular"],
    },
  ]);
  assert.equal(byFamilyName.length, 1);
  assert.equal(
    requestedUrls.filter((u) => u.endsWith("NotoSymbolsCF-Regular.ttf")).length,
    1,
    "expected NotoSymbolsCF-Regular.ttf to be cached after first fetch",
  );
} finally {
  globalThis.fetch = originalFetch;
}

console.log("@f-office/docs converged Node smoke test passed.");
