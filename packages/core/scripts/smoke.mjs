#!/usr/bin/env node
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { brotliCompressSync, deflateRawSync } from "node:zlib";

const scriptsDir = path.dirname(fileURLToPath(import.meta.url));
const pkgDir = path.resolve(scriptsDir, "..");
const distDir = path.join(pkgDir, "dist");
const repoDir = path.resolve(pkgDir, "..", "..");

const browserSource = readFileSync(path.join(pkgDir, "dist", "browser.js"), "utf8");
const workerSource = readFileSync(path.join(pkgDir, "dist", "worker.js"), "utf8");
assert.ok(
  !browserSource.includes("node:fs"),
  "browser entrypoint must not reference node:fs",
);
assert.ok(
  !workerSource.includes("node:fs"),
  "worker entrypoint must not reference node:fs",
);

const {
  init,
  Renderer,
  callTool,
  createMemorySource,
  loadFontsFor,
  loadFontsForCall,
  toolNeeds,
  wasmMemoryBytes,
} = await import(
  path.join(pkgDir, "dist", "node.js")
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

const sampleEntries = [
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
    '<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri"/><w:sz w:val="48"/></w:rPr><w:t>Hello F-Office</w:t></w:r></w:p></w:body></w:document>',
  ],
];
const sampleDocx = makeZip(sampleEntries);

await init();
assert.ok(wasmMemoryBytes() > 0, "expected wasmMemoryBytes() > 0 after init()");
const targets = Renderer.targets();
assert.deepEqual(targets, ["word-win"], `expected only stable target word-win, got ${targets}`);

const needs = Renderer.fontsNeeded(sampleDocx, { target: "word-win" });
assert.ok(needs.length >= 1, "expected at least one font need");

// Verify the generated WASM glue + declarations expose ONLY the 4 canonical open/discovery
// methods and none of the 5 deleted legacy/alias exports.
const rawGlue = await import(pathToFileURL(path.join(distDir, "wasm", "f_office_wasm.js")).href);
const rawDts = readFileSync(path.join(distDir, "wasm", "f_office_wasm.d.ts"), "utf8");
for (const removed of [
  "openDocxMobile",
  "openDocxWithOptions",
  "openDocxSourceWithOptions",
  "fontsNeededWithOptions",
  "fontsNeededSourceWithOptions",
]) {
  assert.equal(
    typeof rawGlue.Renderer[removed],
    "undefined",
    `expected static Renderer.${removed} to be deleted`,
  );
  assert.equal(
    typeof rawGlue.Renderer.prototype[removed],
    "undefined",
    `expected instance Renderer.prototype.${removed} to be deleted`,
  );
  assert.ok(!rawDts.includes(`${removed}(`), `expected ${removed} absent from f_office_wasm.d.ts`);
}
for (const staticName of ["fontsNeeded", "fontsNeededSource"]) {
  assert.equal(
    typeof rawGlue.Renderer[staticName],
    "function",
    `expected static Renderer.${staticName}`,
  );
}
for (const instName of ["openDocx", "openDocxSource"]) {
  assert.equal(
    typeof rawGlue.Renderer.prototype[instName],
    "function",
    `expected instance Renderer.prototype.${instName}`,
  );
}
// Bare target strings (non-JSON) must fail at the raw WASM boundary.
assert.throws(() => rawGlue.Renderer.fontsNeeded(sampleDocx, "word-win"), /invalid open options/);
// Unknown fields, invalid target, invalid clock, and invalid markupMode must throw.
assert.throws(
  () => Renderer.fontsNeeded(sampleDocx, { target: "word-99" }),
  /cannot lay out for the target/,
);
assert.throws(
  () => Renderer.fontsNeeded(sampleDocx, { now: "yesterday" }),
  /cannot read the date and time/,
);
assert.throws(
  () => Renderer.fontsNeeded(sampleDocx, { markupMode: "bogus" }),
  /unknown markup mode/,
);
// All 4 markup modes, explicit clock, mobile limits, and source vs memory parity work.
for (const markupMode of ["no-markup", "simple-markup", "all-markup", "original"]) {
  const memNeeds = Renderer.fontsNeeded(sampleDocx, {
    target: "word-win",
    now: "2026-01-01T00:00:00Z",
    limits: "mobile",
    markupMode,
  });
  const srcNeeds = Renderer.fontsNeededSource(createMemorySource(sampleDocx), {
    target: "word-win",
    now: "2026-01-01T00:00:00Z",
    limits: "mobile",
    markupMode,
  });
  assert.deepEqual(srcNeeds, memNeeds, `source/memory fontsNeeded mismatch for ${markupMode}`);
}

const renderer = new Renderer();
try {
  const carlito = readFileSync(path.join(repoDir, "tests", "fonts", "Carlito-Regular.ttf"));
  assert.equal(renderer.addFont(new Uint8Array(carlito)), 1);

  // Carlito can stand in for Calibri, but word-win does not list Carlito itself; Andalus is
  // listed as lacking with Arial as its Word-for-Windows substitute.
  const customDocx = makeZip(
    sampleEntries.map(([name, xml]) => [name, xml.replaceAll("Calibri", "Carlito")]),
  );
  const andalusDocx = makeZip(
    sampleEntries.map(([name, xml]) => [name, xml.replaceAll("Calibri", "Andalus")]),
  );
  const installedFonts = ["Carlito", "carlito", "calibri", "  "];
  const defaultAndalusNeeds = Renderer.fontsNeeded(andalusDocx);
  const customAndalusNeeds = Renderer.fontsNeeded(andalusDocx, { installedFonts: ["andalus"] });
  const customAndalusSourceNeeds = Renderer.fontsNeededSource(
    createMemorySource(andalusDocx),
    { installedFonts: ["andalus"] },
  );
  assert.deepEqual(customAndalusSourceNeeds, customAndalusNeeds);
  const defaultAndalusNeed = defaultAndalusNeeds.find((need) => need.family === "Andalus");
  assert.ok(defaultAndalusNeed, "expected Andalus need under default target");
  assert.ok(
    defaultAndalusNeed.tried.includes("Arial"),
    "default word-win target should include Arial substitute for lacking Andalus",
  );
  const customAndalusNeed = customAndalusNeeds.find((need) => need.family === "Andalus");
  assert.ok(customAndalusNeed, "expected Andalus need with installedFonts");
  assert.equal(customAndalusNeed.tried[0], "Andalus");
  assert.ok(
    !customAndalusNeed.tried.includes("Arial"),
    "installedFonts should remove Arial substitute for Andalus",
  );

  function needsCarlito(doc) {
    try {
      return doc.fontNeeds().some((need) => need.family === "Carlito");
    } finally {
      doc.free();
    }
  }
  assert.equal(needsCarlito(renderer.openDocx(customDocx, { installedFonts })), false);
  assert.equal(
    needsCarlito(renderer.openDocx(customDocx, { installedFonts, limits: "mobile" })),
    false,
  );
  assert.equal(
    needsCarlito(renderer.openDocxSource(createMemorySource(customDocx), { installedFonts })),
    false,
  );
  // Opening again without installedFonts restores the default word-win listing.
  assert.equal(needsCarlito(renderer.openDocx(customDocx)), true);

  // Pass 1 of loadFontsFor must forward installedFonts to Renderer.fontsNeeded.
  const freshRenderer = new Renderer();
  try {
    const requestedAndalus = [];
    await loadFontsFor(
      freshRenderer,
      andalusDocx,
      async (family) => {
        requestedAndalus.push(family);
        return null;
      },
      { installedFonts: ["andalus"] },
    );
    assert.ok(
      !requestedAndalus.includes("Arial"),
      `expected Pass 1 with installedFonts not to request Arial, got ${requestedAndalus}`,
    );

    const requested = [];
    const loaded = await loadFontsFor(
      freshRenderer,
      customDocx,
      async (family) => {
        requested.push(family);
        return family.toLowerCase() === "carlito" ? new Uint8Array(carlito) : null;
      },
      { installedFonts },
    );
    assert.ok(requested.includes("Carlito"), `expected Pass 1 to request Carlito, got ${requested}`);
    assert.deepEqual(loaded, ["Carlito"]);
    assert.equal(needsCarlito(freshRenderer.openDocx(customDocx, { installedFonts })), false);
  } finally {
    freshRenderer.free();
  }

  const doc = renderer.openDocx(sampleDocx, { target: "word-win", limits: "mobile" });
  try {
    assert.equal(doc.pageCount(), 1);
    assert.equal(doc.pageSizes().length, 1);
    const page = doc.renderPage(0, 72);
    try {
      assert.ok(page.width > 0 && page.height > 0);
      assert.equal(page.pixels.length, page.width * page.height * 4);
    } finally {
      page.free();
    }
    const tile = doc.renderRegion(0, { x: 16, y: 16, width: 64, height: 64 }, 72);
    try {
      assert.equal(tile.width, 64);
      assert.equal(tile.height, 64);
      assert.equal(tile.pixels.length, 64 * 64 * 4);
    } finally {
      tile.free();
    }
    const pdf = doc.writePdf();
    assert.equal(Buffer.from(pdf.subarray(0, 5)).toString("ascii"), "%PDF-");

    // Verify streaming writePdfTo matches writePdf byte-for-byte.
    const streamedChunks = [];
    const pdfWarnings = doc.writePdfTo((chunk) => {
      streamedChunks.push(Buffer.from(chunk));
    });
    assert.deepEqual(pdfWarnings, []);
    assert.ok(streamedChunks.length >= 1, "expected at least one PDF chunk");
    const streamedPdf = Buffer.concat(streamedChunks);
    assert.deepEqual(streamedPdf, Buffer.from(pdf));

    // Verify whole-document search over compact TextMap without rendering offscreen pages.
    const hits = doc.search("f-office");
    assert.equal(hits.length, 1);
    assert.equal(hits[0].page, 0);
    assert.equal(hits[0].range.start, 6);
    assert.equal(hits[0].range.end, 14);
    assert.ok(hits[0].snippet.includes("Hello F-Office"));
    assert.equal(hits[0].rects.length, 1);
    assert.ok(hits[0].rects[0].width > 0 && hits[0].rects[0].height > 0);
    assert.equal(doc.search("f-office", { caseSensitive: true }).length, 0);
    assert.equal(doc.search("Hello", { wholeWord: true }).length, 1);
    assert.equal(doc.search("Hell", { wholeWord: true }).length, 0);
  } finally {
    doc.free();
  }

  // Verify zero-copy random-access ByteSource path (fontsNeededSource + openDocxSource).
  let readCalls = 0;
  const memSource = createMemorySource(sampleDocx);
  const countingSource = {
    byteLength: memSource.byteLength,
    readAt(offset, length) {
      readCalls += 1;
      return memSource.readAt(offset, length);
    },
  };
  const sourceNeeds = Renderer.fontsNeededSource(countingSource, { target: "word-win" });
  assert.deepEqual(sourceNeeds, needs);
  assert.ok(readCalls > 0, "expected random-access readAt calls");
  assert.throws(
    () =>
      Renderer.fontsNeededSource({
        byteLength: -1,
        readAt: () => new Uint8Array(),
      }),
    /byteLength|length|integer|finite|non-negative/i,
  );
  assert.throws(
    () =>
      Renderer.fontsNeededSource({
        byteLength: 128,
        readAt: () => {
          throw new Error("simulated source read failure");
        },
      }),
    /simulated source read failure|cannot open/,
  );

  const docFromSource = renderer.openDocxSource(countingSource, {
    target: "word-win",
    limits: "mobile",
  });
  try {
    assert.equal(docFromSource.pageCount(), 1);
    const pdfFromSource = docFromSource.writePdf();
    assert.equal(
      Buffer.from(pdfFromSource.subarray(0, 5)).toString("ascii"),
      "%PDF-",
    );
  } finally {
    docFromSource.free();
  }
} finally {
  renderer.free();
}

// Verify pure-Rust WOFF2 decoding in WASM Renderer.addFont().
function encodeBase128(value) {
  const out = [];
  let v = value >>> 0;
  do {
    out.unshift(v & 0x7f);
    v >>>= 7;
  } while (v !== 0);
  for (let i = 0; i < out.length - 1; i += 1) {
    out[i] |= 0x80;
  }
  return Buffer.from(out);
}

function wrapSfntAsWoff2(sfnt) {
  const numTables = sfnt.readUInt16BE(4);
  const dirParts = [];
  const rawParts = [];
  let sfntSize = 12 + numTables * 16;
  for (let i = 0; i < numTables; i += 1) {
    const rec = 12 + i * 16;
    const tag = sfnt.subarray(rec, rec + 4);
    const offset = sfnt.readUInt32BE(rec + 8);
    const length = sfnt.readUInt32BE(rec + 12);
    const tagStr = tag.toString("ascii");
    const flags = tagStr === "glyf" || tagStr === "loca" ? 0xc0 | 63 : 63;
    dirParts.push(Buffer.from([flags]), tag, encodeBase128(length));
    rawParts.push(sfnt.subarray(offset, offset + length));
    sfntSize += (length + 3) & ~3;
  }
  const directory = Buffer.concat(dirParts);
  const compressed = brotliCompressSync(Buffer.concat(rawParts));
  const totalLen = (48 + directory.length + compressed.length + 3) & ~3;
  const header = Buffer.alloc(48);
  header.write("wOF2", 0, "ascii");
  sfnt.copy(header, 4, 0, 4);
  header.writeUInt32BE(totalLen, 8);
  header.writeUInt16BE(numTables, 12);
  header.writeUInt32BE(sfntSize, 16);
  header.writeUInt32BE(compressed.length, 20);
  const pad = Buffer.alloc(totalLen - (48 + directory.length + compressed.length));
  return new Uint8Array(Buffer.concat([header, directory, compressed, pad]));
}

const woff2Renderer = new Renderer();
try {
  const carlitoBuf = readFileSync(path.join(repoDir, "tests", "fonts", "Carlito-Regular.ttf"));
  const woff2Bytes = wrapSfntAsWoff2(carlitoBuf);
  assert.equal(woff2Renderer.addFont(woff2Bytes), 1);
  const woff2Doc = woff2Renderer.openDocx(sampleDocx, { target: "word-win" });
  try {
    assert.equal(woff2Doc.pageCount(), 1);
    const woff2Pdf = woff2Doc.writePdf();
    assert.equal(Buffer.from(woff2Pdf.subarray(0, 5)).toString("ascii"), "%PDF-");
    assert.equal(woff2Doc.search("f-office").length, 1);
  } finally {
    woff2Doc.free();
  }
} finally {
  woff2Renderer.free();
}

const toolList = JSON.parse(readFileSync(path.join(pkgDir, "dist", "foffice-mcp.json"), "utf8"));
assert.ok(
  toolList.tools.some((tool) => tool.name === "convert"),
  "expected the tool list of foffice mcp",
);
assert.deepEqual(toolNeeds("read", { file: "/Drafts/a.docx" }), {
  layout: "optional",
  network: false,
  reads: ["Drafts/a.docx"],
  folderReads: [],
  folderExtensions: [],
  folders: [],
  fonts: [],
});
assert.deepEqual(toolNeeds("convert", { file: "Drafts", to: "pdf", outdir: "PDF" }), {
  layout: "required",
  network: false,
  reads: ["Drafts"],
  folderReads: ["Drafts"],
  folderExtensions: ["docx", "dotx", "docm"],
  folders: ["PDF"],
  fonts: [],
});
// The pictures that an edit list adds are files that the host gives.
assert.deepEqual(
  toolNeeds("edit", {
    file: "a.docx",
    dry_run: true,
    edits: [{ op: "add", at: "p1", pos: "after", inline: { file: "Pictures/chart.png", descr: "A" } }],
  }).reads,
  ["a.docx", "Pictures/chart.png"],
);
assert.equal(toolNeeds("new", { file: "a.docx" }).layout, "none");
assert.equal(toolNeeds("report", { file: "a.docx" }).network, true);
const made = await callTool("new", { file: "Drafts/blank.docx" });
assert.equal(made.failed, false, made.text);
assert.deepEqual(made.written.map((file) => file.path), ["Drafts/blank.docx"]);
// A comment that names no date takes the time of the call, which the host gives.
const commented = await callTool(
  "edit",
  {
    file: "Drafts/blank.docx",
    out: "Drafts/commented.docx",
    author: "Ann",
    edits: [{ op: "add", at: "p1", comment: { value: "Check." } }],
  },
  { files: made.written },
  { now: new Date("2026-12-11T12:00:00Z") },
);
assert.equal(commented.failed, false, commented.text);
const comments = await callTool(
  "read",
  { file: "Drafts/commented.docx", comments: true },
  { files: commented.written },
);
assert.deepEqual(
  JSON.parse(comments.text).comments.map((comment) => comment.date),
  ["2026-12-11T12:00:00Z"],
);
// The labels of the comment's balloon, which the layout writes in Segoe UI on Word for Windows
// with all markup, need their font also where the file is read without markup.
assert.ok(
  Renderer.fontsNeeded(commented.written[0].bytes).some((need) => need.family === "Segoe UI"),
  "a file with a comment needs the font of its balloons",
);
const unlaid = await callTool(
  "convert",
  { file: "Drafts/blank.docx", to: "png" },
  { files: made.written },
);
assert.ok(unlaid.text.startsWith("error[no-fonts]: "), unlaid.text);
const toolRenderer = new Renderer();
try {
  toolRenderer.addFont(
    new Uint8Array(readFileSync(path.join(repoDir, "tests", "fonts", "Carlito-Regular.ttf"))),
  );
  const drawn = await toolRenderer.callTool(
    "convert",
    { file: "Drafts/blank.docx", to: "png", pages: { first: 1, last: 1 }, dpi: 72 },
    { files: made.written },
  );
  assert.equal(drawn.failed, false, drawn.text);
  assert.deepEqual(drawn.blocks.map((block) => block.kind), ["image"]);

  // An edit that adds an equation draws it with the math font: the renderer asks for it before
  // the call, also in a dry run, and asks again after each font that it adds.
  const equation = {
    file: "Drafts/blank.docx",
    dry_run: true,
    edits: [
      {
        op: "add",
        at: "p1",
        pos: "after",
        value:
          '<w:p><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath></w:p>',
      },
    ],
  };
  assert.deepEqual(toolRenderer.toolNeeds("edit", equation).fonts, []);
  assert.ok(
    toolRenderer
      .toolNeeds("edit", equation, { files: made.written })
      .fonts.some((need) => need.family === "Cambria Math"),
    "an edit that adds an equation needs the math font",
  );
  const asked = [];
  const loaded = await loadFontsForCall(
    toolRenderer,
    "edit",
    equation,
    { files: made.written },
    async (family) => {
      asked.push(family);
      return null;
    },
  );
  assert.deepEqual(loaded, []);
  assert.ok(asked.includes("Cambria Math"), asked.join(", "));
  assert.equal(new Set(asked).size, asked.length, "each family is asked once");

  // A folder of the host: its Word files at any depth, by their paths under it.
  const folder = await toolRenderer.callTool(
    "convert",
    { file: "Drafts", to: "pdf", outdir: "PDF" },
    {
      folders: ["Drafts"],
      files: [
        { path: "Drafts/blank.docx", bytes: made.written[0].bytes },
        { path: "Drafts/Old/blank.docx", bytes: made.written[0].bytes },
      ],
    },
  );
  assert.equal(folder.failed, false, folder.text);
  assert.deepEqual(
    folder.blocks.map((block) => block.path),
    ["PDF/Old/blank.pdf", "PDF/blank.pdf"],
  );
} finally {
  toolRenderer.free();
}

// The host sends the requests of report; the engine keeps the form, the replies and the polls.
const sent = [];
const reported = await callTool(
  "report",
  { file: "Drafts/blank.docx", wait: true, endpoint: "https://checks.example" },
  { files: made.written },
  {
    fetch: async (request) => {
      sent.push({
        method: request.method,
        url: request.url,
        token: request.headers.get("X-Manage-Token"),
        type: request.headers.get("Content-Type"),
        size: (await request.arrayBuffer()).byteLength,
      });
      const reply =
        request.method === "POST"
          ? { id: "c1", manage_token: "t1", access_mode: "private" }
          : { reference: { status: "ready" }, runs: [{ status: "ready", mean_page_similarity_ratio: 0.99 }] };
      return new Response(JSON.stringify(reply), { status: request.method === "POST" ? 201 : 200 });
    },
  },
);
assert.equal(reported.failed, false, reported.text);
assert.equal(JSON.parse(reported.text).status, "ready");
assert.deepEqual(
  sent.map(({ method, url, token }) => [method, url, token]),
  [
    ["POST", "https://checks.example/api/checks", null],
    ["GET", "https://checks.example/api/checks/c1", "t1"],
  ],
);
assert.ok(sent[0].type.startsWith("multipart/form-data; boundary="), sent[0].type);
assert.ok(sent[0].size > made.written[0].bytes.length);
assert.equal(sent[1].size, 0);
const refused = await callTool(
  "report",
  { file: "Drafts/blank.docx" },
  { files: made.written },
  {
    fetch: async () => {
      throw new Error("this host sends no request to that origin");
    },
  },
);
assert.ok(refused.text.startsWith("error[network]: POST https://f-office.org/api/checks: "), refused.text);

console.log(`@f-office/core Node smoke test passed (wasmMemoryBytes=${wasmMemoryBytes()}).`);
