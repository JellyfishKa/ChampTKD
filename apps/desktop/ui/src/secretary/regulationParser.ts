import type { SecretaryDayPlan, SecretaryInput } from "../api";
import { serializeCategoryRules } from "./CategorySchemeEditor";
import regGrammar from "./regulation-grammar.json";

export type SecretaryDate = SecretaryInput["date"];

export type MissingField =
  | "name"
  | "date"
  | "ageRule"
  | "tiedThird"
  | "separation"
  | "categories";

export interface RegulationDetails {
  venue?: string;
  startTime?: string;
  chiefJudge?: string;
  chiefSecretary?: string;
  boutFormatNote?: string;
  sparringAgeNote?: string;
}

export interface ParsedRegulation {
  name?: string;
  date?: SecretaryDate;
  endDate?: SecretaryDate;
  ageRule?: NonNullable<SecretaryInput["ageRule"]>;
  tiedThird?: NonNullable<SecretaryInput["tiedThird"]>;
  separation?: NonNullable<SecretaryInput["separation"]>;
  dayPlanPatch?: Partial<SecretaryDayPlan>;
  details: RegulationDetails;
  categoryRows: string[][];
  categoryRules: string;
  missing: MissingField[];
  warnings: ("scannedPdf" | "noCategories" | "lateStartTime" | "missingWeights" | "ambiguousTulsCount")[];
  rawTextLength: number;
}

const P = regGrammar.patterns;
const PROG = regGrammar.programmes;
const rx = (pattern: string, flags = "i") => new RegExp(pattern, flags);

const RX = {
  gupTypo: rx(regGrammar.gupTypo, "gi"),
  ruDateCrossYear: rx(P.ruDateCrossYear),
  ruDateCrossMonth: rx(P.ruDateCrossMonth),
  ruDateRange: rx(P.ruDateRange),
  ruDateSingle: rx(P.ruDateSingle),
  datePriority: rx(P.datePriority),
  dateDeadline: rx(P.dateDeadline),
  titleHeader: rx(P.titleHeader),
  titleStop: rx(P.titleStop),
  titleStopExtra: rx(P.titleStopExtra),
  titleFallback: rx(P.titleFallback),
  titleSkip: rx(P.titleSkip),
  shortDateBeforeClock: rx(P.shortDateBeforeClock, "gi"),
  namedDateBeforeClock: rx(P.namedDateBeforeClock, "gi"),
  dateJoin: rx(P.dateJoin),
  startTime: rx(P.startTime),
  venueLine: rx(P.venueLine),
  venueAfterDate: rx(P.venueAfterDate),
  venueBeforeStart: rx(P.venueBeforeStart),
  chiefJudge: rx(P.chiefJudge),
  chiefSecretary: rx(P.chiefSecretary),
  personFio: new RegExp(P.personFio),
  boutFormatNote: rx(P.boutFormatNote),
  sparringAgeNote: rx(P.sparringAgeNote),
  gupUp: rx(P.gupUp),
  danUp: rx(P.danUp),
  gupRange: rx(P.gupRange),
  danRange: rx(P.danRange),
  singleGup: rx(P.singleGup),
  singleDan: rx(P.singleDan),
  blackBelt: rx(P.blackBelt),
  colorBelt: rx(P.colorBelt),
  weightTrigger: rx(P.weightTrigger),
  weightParenInclude: rx(P.weightParenInclude),
  weightParenExclude: rx(P.weightParenExclude),
  weightOpenStrip: rx(P.weightOpenStrip, "gi"),
  weightNum: rx(P.weightNum, "gi"),
  weightDo: rx(P.weightDo),
  ageRange: rx(P.ageRange),
  agePlus: rx(P.agePlus),
  bornOlder: rx(P.bornOlder),
  bornList: rx(P.bornList),
  singleBorn: rx(P.singleBorn),
  usesBirthYears: rx(P.usesBirthYears),
  sexM: rx(P.sexM),
  sexF: rx(P.sexF),
  teamWord: rx(P.teamWord),
  discTraditional: rx(P.discTraditional),
  discFullLight: rx(P.discFullLight),
  discLightLow: rx(P.discLightLow),
  discSparring: rx(P.discSparring),
  discTul: rx(P.discTul),
  discBreaking: rx(P.discBreaking),
  discPower: rx(P.discPower),
  discChildPower: rx(P.discChildPower),
  discSpecial: rx(P.discSpecial),
  splitJunior: rx(P.splitJunior),
  splitJuniorTail: rx(P.splitJuniorTail),
  splitQualTail: rx(P.splitQualTail),
  ageByYear: rx(P.ageByYear),
  ageFullYears: rx(P.ageFullYears),
  ageItfMinus: rx(P.ageItfMinus),
  thirdTwo: rx(P.thirdTwo),
  thirdReround: rx(P.thirdReround),
  sepClubRegion: rx(P.sepClubRegion),
  sepClub: rx(P.sepClub),
  sepRegion: rx(P.sepRegion),
  sepCoach: rx(P.sepCoach),
  twoTuls: rx(P.twoTuls),
  twoTulsScoped: rx(P.twoTulsScoped),
  modelHeader: rx(P.modelHeader),
  festivalWord: rx(P.festivalWord),
  footerStop: rx(P.footerStop),
  strikeLegendStart: rx(P.strikeLegendStart),
  strikeLegendEnd: rx(P.strikeLegendEnd),
  subgroupNote: rx(P.subgroupNote),
  ignoreNote: rx(P.ignoreNote),
  hdrTul: rx(P.hdrTul),
  hdrWeights: rx(P.hdrWeights),
  hdrPower: rx(P.hdrPower),
  hdrBreaking: rx(P.hdrBreaking),
  tulExercises: rx(P.tulExercises),
  danWord: rx(regGrammar.dan),
};

function decodeXmlEntities(text: string): string {
  return text
    .replace(/&amp;/g, "&")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&#(\d+);/g, (_, n) => String.fromCodePoint(Number(n)))
    .replace(/&#x([0-9a-fA-F]+);/g, (_, h) => String.fromCodePoint(parseInt(h, 16)));
}

async function inflateStream(format: "deflate-raw" | "deflate", data: Uint8Array): Promise<Uint8Array> {
  if (typeof DecompressionStream === "undefined") {
    throw new Error("no_decompression");
  }
  const stream = new DecompressionStream(format);
  const writer = stream.writable.getWriter();
  const writePromise = writer.write(data as BufferSource).then(() => writer.close());
  const reader = stream.readable.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      chunks.push(value);
      total += value.byteLength;
    }
    await writePromise;
  } catch (err) {
    await writePromise.catch(() => undefined);
    throw err;
  }
  const out = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    out.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return out;
}

/** Extract plain text (preserving paragraphs & table rows) from a .docx ZIP buffer. */
export async function extractDocxText(buffer: ArrayBuffer): Promise<string> {
  const bytes = new Uint8Array(buffer);
  const view = new DataView(buffer);
  let eocd = -1;
  for (let i = bytes.length - 22; i >= Math.max(0, bytes.length - 65558); i--) {
    if (view.getUint32(i, true) === 0x06054b50) {
      eocd = i;
      break;
    }
  }
  if (eocd < 0) throw new Error("invalid_docx");

  const cdOffset = view.getUint32(eocd + 16, true);
  const cdEntries = view.getUint16(eocd + 10, true);
  const decoder = new TextDecoder("utf-8");
  let pos = cdOffset;
  let xmlText = "";

  for (let i = 0; i < cdEntries && pos + 46 <= bytes.length; i++) {
    if (view.getUint32(pos, true) !== 0x02014b50) break;
    const method = view.getUint16(pos + 10, true);
    const compSize = view.getUint32(pos + 20, true);
    const nameLen = view.getUint16(pos + 28, true);
    const extraLen = view.getUint16(pos + 30, true);
    const commentLen = view.getUint16(pos + 32, true);
    const localOffset = view.getUint32(pos + 42, true);
    const name = decoder.decode(bytes.subarray(pos + 46, pos + 46 + nameLen));
    pos += 46 + nameLen + extraLen + commentLen;

    if (name !== "word/document.xml") continue;
    if (localOffset + 30 > bytes.length || view.getUint32(localOffset, true) !== 0x04034b50) {
      throw new Error("invalid_docx");
    }
    const localNameLen = view.getUint16(localOffset + 26, true);
    const localExtraLen = view.getUint16(localOffset + 28, true);
    const dataStart = localOffset + 30 + localNameLen + localExtraLen;
    const raw = bytes.subarray(dataStart, dataStart + compSize);
    const plain = method === 0 ? raw : method === 8 ? await inflateStream("deflate-raw", raw) : null;
    if (!plain) throw new Error("unsupported_compression");
    xmlText = decoder.decode(plain);
    break;
  }

  if (!xmlText) throw new Error("invalid_docx");

  const structured = xmlText
    .replace(/<\/w:tc>/g, "\t")
    .replace(/<\/w:tr>/g, "\n")
    .replace(/<\/w:p>/g, "\n")
    .replace(/<w:br\b[^>]*\/>/g, "\n")
    .replace(/<w:tab\b[^>]*\/>/g, "\t")
    .replace(/<[^>]+>/g, "");

  return decodeXmlEntities(structured)
    .split(/\r?\n/)
    .map((line) => line.replace(/[ \t]+/g, " ").trim())
    .filter(Boolean)
    .join("\n");
}

interface PdfCMap {
  codeHexLen: number;
  map: Map<string, string>;
}

function decodeUtf16Hex(hex: string): string {
  const clean = hex.replace(/\s+/g, "");
  let out = "";
  if (clean.length === 2) {
    return String.fromCharCode(parseInt(clean, 16));
  }
  for (let i = 0; i + 3 < clean.length; i += 4) {
    out += String.fromCharCode(parseInt(clean.slice(i, i + 4), 16));
  }
  return out;
}

function parseToUnicodeCMap(text: string): PdfCMap {
  const map = new Map<string, string>();
  let codeHexLen = 4;

  const csr = /begincodespacerange([\s\S]*?)endcodespacerange/g;
  const csrMatch = csr.exec(text);
  if (csrMatch) {
    const firstHex = /<([0-9a-fA-F]+)>/.exec(csrMatch[1]);
    if (firstHex) codeHexLen = firstHex[1].length;
  }

  for (const block of text.matchAll(/beginbfchar([\s\S]*?)endbfchar/g)) {
    for (const pair of block[1].matchAll(/<([0-9a-fA-F]+)>\s*<([0-9a-fA-F]+)>/g)) {
      const src = pair[1].toUpperCase();
      codeHexLen = src.length;
      map.set(src, decodeUtf16Hex(pair[2]));
    }
  }

  for (const block of text.matchAll(/beginbfrange([\s\S]*?)endbfrange/g)) {
    const body = block[1];
    for (const arr of body.matchAll(/<([0-9a-fA-F]+)>\s*<([0-9a-fA-F]+)>\s*\[([^\]]+)\]/g)) {
      const start = parseInt(arr[1], 16);
      const len = arr[1].length;
      codeHexLen = len;
      const targets = [...arr[3].matchAll(/<([0-9a-fA-F]+)>/g)].map((m) => m[1]);
      for (let i = 0; i < targets.length; i++) {
        map.set((start + i).toString(16).toUpperCase().padStart(len, "0"), decodeUtf16Hex(targets[i]));
      }
    }
    for (const rng of body.matchAll(/<([0-9a-fA-F]+)>\s*<([0-9a-fA-F]+)>\s*<([0-9a-fA-F]+)>/g)) {
      const start = parseInt(rng[1], 16);
      const end = parseInt(rng[2], 16);
      const len = rng[1].length;
      codeHexLen = len;
      let dst = parseInt(rng[3], 16);
      const dstLen = rng[3].length;
      for (let c = start; c <= end && c - start <= 1024; c++, dst++) {
        const key = c.toString(16).toUpperCase().padStart(len, "0");
        const val = dst.toString(16).toUpperCase().padStart(dstLen, "0");
        map.set(key, decodeUtf16Hex(val));
      }
    }
  }

  return { codeHexLen, map };
}

function decodePdfString(raw: string, cmap?: PdfCMap): string {
  const trimmed = raw.trim();
  if (trimmed.startsWith("<") && trimmed.endsWith(">")) {
    const hex = trimmed.slice(1, -1).replace(/\s+/g, "").toUpperCase();
    if (hex.length < 2) return "";
    if (cmap && cmap.map.size > 0) {
      const step = cmap.codeHexLen || 4;
      let out = "";
      let matched = 0;
      for (let i = 0; i + step <= hex.length; i += step) {
        const key = hex.slice(i, i + step);
        const mapped = cmap.map.get(key);
        if (mapped !== undefined) {
          out += mapped;
          matched++;
        }
      }
      if (matched > 0) return out;
    }
    const bytes = new Uint8Array(Math.floor(hex.length / 2));
    for (let i = 0; i < bytes.length; i++) {
      bytes[i] = parseInt(hex.slice(i * 2, i * 2 + 2), 16);
    }
    if (bytes.length >= 2 && bytes[0] === 0xfe && bytes[1] === 0xff) {
      let out = "";
      for (let i = 2; i + 1 < bytes.length; i += 2) {
        out += String.fromCharCode((bytes[i] << 8) | bytes[i + 1]);
      }
      return out;
    }
    return new TextDecoder("windows-1251").decode(bytes);
  }
  const inner = trimmed.startsWith("(") && trimmed.endsWith(")") ? trimmed.slice(1, -1) : trimmed;
  let out = "";
  for (let i = 0; i < inner.length; i++) {
    const ch = inner[i];
    if (ch === "\\" && i + 1 < inner.length) {
      const next = inner[++i];
      if (next === "n") out += "\n";
      else if (next === "r") out += "\r";
      else if (next === "t") out += "\t";
      else if (next >= "0" && next <= "7") {
        let oct = next;
        while (oct.length < 3 && i + 1 < inner.length && inner[i + 1] >= "0" && inner[i + 1] <= "7") {
          oct += inner[++i];
        }
        out += String.fromCharCode(parseInt(oct, 8));
      } else {
        out += next;
      }
    } else {
      out += ch;
    }
  }
  return out;
}

/** Extract text from a text-layer PDF buffer, including Word/LibreOffice Type0 ToUnicode CMaps. */
export async function extractPdfText(buffer: ArrayBuffer): Promise<string> {
  const bytes = new Uint8Array(buffer);
  const latin1 = new TextDecoder("latin1").decode(bytes);

  const objStreams = new Map<number, Uint8Array>();
  const fontToCmapObj = new Map<number, number>();
  const aliasToFontObj = new Map<string, number>();
  const contentObjOrder: number[] = [];

  const objRe = /(\d+)\s+\d+\s+obj\b([\s\S]*?)endobj/g;
  let objMatch: RegExpExecArray | null;
  while ((objMatch = objRe.exec(latin1)) !== null) {
    const objNum = Number(objMatch[1]);
    const body = objMatch[2];

    const toUnicode = /\/ToUnicode\s+(\d+)\s+\d+\s+R/.exec(body);
    if (toUnicode) {
      fontToCmapObj.set(objNum, Number(toUnicode[1]));
    }

    const fontDict = /\/Font\s*<<([^>]*)>>/.exec(body);
    if (fontDict) {
      for (const f of fontDict[1].matchAll(/\/([A-Za-z0-9_-]+)\s+(\d+)\s+\d+\s+R/g)) {
        aliasToFontObj.set(f[1], Number(f[2]));
      }
    }

    if (/\/Type\s*\/Page\b(?!s)/.test(body)) {
      const single = /\/Contents\s+(\d+)\s+\d+\s+R/.exec(body);
      if (single) {
        contentObjOrder.push(Number(single[1]));
      } else {
        const arr = /\/Contents\s*\[([^\]]+)\]/.exec(body);
        if (arr) {
          for (const ref of arr[1].matchAll(/(\d+)\s+\d+\s+R/g)) {
            contentObjOrder.push(Number(ref[1]));
          }
        }
      }
    }

    const streamStart = /stream\r?\n/.exec(body);
    if (streamStart) {
      const absStreamStart = objMatch.index + objMatch[0].indexOf(body) + streamStart.index + streamStart[0].length;
      const endPos = body.indexOf("endstream", streamStart.index + streamStart[0].length);
      if (endPos > 0) {
        let absEnd = objMatch.index + objMatch[0].indexOf(body) + endPos;
        while (absEnd > absStreamStart && (bytes[absEnd - 1] === 0x0a || bytes[absEnd - 1] === 0x0d)) {
          absEnd--;
        }
        objStreams.set(objNum, bytes.subarray(absStreamStart, absEnd));
      }
    }
  }

  async function readStreamText(raw: Uint8Array): Promise<string> {
    if (raw.length > 2 && raw[0] === 0x78) {
      try {
        const inflated = await inflateStream("deflate", raw);
        return new TextDecoder("latin1").decode(inflated);
      } catch {
        // Fall back to raw bytes.
      }
    }
    return new TextDecoder("latin1").decode(raw);
  }

  const cmapsByObj = new Map<number, PdfCMap>();
  for (const cmapObj of new Set(fontToCmapObj.values())) {
    const raw = objStreams.get(cmapObj);
    if (!raw) continue;
    const text = await readStreamText(raw);
    if (text.includes("beginbfchar") || text.includes("beginbfrange")) {
      cmapsByObj.set(cmapObj, parseToUnicodeCMap(text));
    }
  }

  const aliasToCmap = new Map<string, PdfCMap>();
  for (const [alias, fontObj] of aliasToFontObj.entries()) {
    const cmapObj = fontToCmapObj.get(fontObj);
    if (cmapObj !== undefined) {
      const cmap = cmapsByObj.get(cmapObj);
      if (cmap) aliasToCmap.set(alias, cmap);
    }
  }

  const streamsToScan: Uint8Array[] = [];
  if (contentObjOrder.length > 0) {
    for (const id of contentObjOrder) {
      const s = objStreams.get(id);
      if (s) streamsToScan.push(s);
    }
  } else {
    for (const [id, s] of objStreams.entries()) {
      if (!cmapsByObj.has(id)) streamsToScan.push(s);
    }
  }

  const outLines: string[] = [];
  for (const rawStream of streamsToScan) {
    const content = await readStreamText(rawStream);
    if (!content.includes("Tj") && !content.includes("TJ")) continue;

    let activeCmap: PdfCMap | undefined;
    let currentLine = "";
    let prevY: number | null = null;
    let curY = 0;

    const flushLine = () => {
      const cleaned = currentLine.replace(/[ \t]+/g, " ").trim();
      if (cleaned) outLines.push(cleaned);
      currentLine = "";
    };

    const opRe =
      /\/([A-Za-z0-9_-]+)\s+[\d.-]+\s+Tf|(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s+(-?[\d.]+)\s+Tm|(-?[\d.]+)\s+(-?[\d.]+)\s+T[dD]|\bT\*|\((?:\\.|[^\\)])*\)\s*Tj|<[0-9a-fA-F\s]+>\s*Tj|\[(?:[^[\]]*)\]\s*TJ/g;

    let op: RegExpExecArray | null;
    while ((op = opRe.exec(content)) !== null) {
      const token = op[0];
      if (op[1]) {
        activeCmap = aliasToCmap.get(op[1]);
      } else if (op[7] !== undefined) {
        const y = Number(op[7]);
        if (prevY !== null && Math.abs(y - prevY) > 2.5) {
          flushLine();
        }
        curY = y;
        prevY = y;
      } else if (op[9] !== undefined) {
        const dy = Number(op[9]);
        curY += dy;
        if (Math.abs(dy) > 2.5) {
          flushLine();
          prevY = curY;
        }
      } else if (token === "T*") {
        flushLine();
      } else if (token.endsWith("TJ")) {
        const parts = token.match(/\((?:\\.|[^\\)])*\)|<[0-9a-fA-F\s]+>|-?[\d.]+/g) ?? [];
        for (const p of parts) {
          if (p.startsWith("(") || p.startsWith("<")) {
            currentLine += decodePdfString(p, activeCmap);
          } else {
            const kern = Number(p);
            if (kern < -180 && currentLine && !currentLine.endsWith(" ")) {
              currentLine += " ";
            }
          }
        }
      } else if (token.endsWith("Tj")) {
        const str = token.replace(/\s*Tj$/, "");
        currentLine += decodePdfString(str, activeCmap);
      }
    }
    flushLine();
  }

  return outLines.join("\n");
}

function normalizeText(text: string): string {
  return text
    .replace(RX.gupTypo, regGrammar.gup)
    .replace(/[–—−]/g, "-")
    .replace(/\u00A0/g, " ")
    .replace(/\b200(\d{2})\b/g, "20$1");
}

function isValidCalendarDate(year: number, month: number, day: number): boolean {
  if (month < 1 || month > 12 || day < 1 || day > 31) return false;
  const dt = new Date(Date.UTC(year, month - 1, day));
  return dt.getUTCFullYear() === year && dt.getUTCMonth() === month - 1 && dt.getUTCDate() === day;
}

function findMonthRu(token: string): number | undefined {
  const low = token.toLowerCase();
  return Object.entries(regGrammar.monthsRu).find(([stem]) => low.startsWith(stem))?.[1];
}

function extractDateFromSlice(slice: string): { date?: SecretaryDate; endDate?: SecretaryDate } {
  // Expand a shared month before looking for a single date. An invalid range
  // must not fall through to a successful match of just the second day.
  slice = slice.replace(/(?<![\d.])(\d{1,2})\s*-\s*(\d{1,2})\.(\d{1,2})\.(20\d{2})\b/g, "$1.$3.$4-$2.$3.$4");
  const ruCrossYear = RX.ruDateCrossYear.exec(slice);
  if (ruCrossYear) {
    const m1 = findMonthRu(ruCrossYear[2]);
    const m2 = findMonthRu(ruCrossYear[5]);
    const d1 = Number(ruCrossYear[1]);
    const y1 = Number(ruCrossYear[3]);
    const d2 = Number(ruCrossYear[4]);
    const y2 = Number(ruCrossYear[6]);
    if (
      m1 && m2 &&
      isValidCalendarDate(y1, m1, d1) &&
      isValidCalendarDate(y2, m2, d2) &&
      (y2 > y1 || (y2 === y1 && (m2 > m1 || (m2 === m1 && d2 >= d1))))
    ) {
      return {
        date: { year: y1, month: m1, day: d1 },
        endDate: y1 !== y2 || m1 !== m2 || d1 !== d2 ? { year: y2, month: m2, day: d2 } : undefined,
      };
    }
    if (m1 && m2) return {};
  }
  const ruCrossMonth = RX.ruDateCrossMonth.exec(slice);
  if (ruCrossMonth) {
    const m1 = findMonthRu(ruCrossMonth[2]);
    const m2 = findMonthRu(ruCrossMonth[4]);
    const d1 = Number(ruCrossMonth[1]);
    const d2 = Number(ruCrossMonth[3]);
    const y2 = Number(ruCrossMonth[5]);
    if (m1 && m2) {
      const y1 = m2 < m1 ? y2 - 1 : y2;
      if (isValidCalendarDate(y1, m1, d1) && isValidCalendarDate(y2, m2, d2) && (m1 !== m2 || d1 <= d2)) {
        return {
          date: { year: y1, month: m1, day: d1 },
          endDate: y1 !== y2 || m1 !== m2 || d1 !== d2 ? { year: y2, month: m2, day: d2 } : undefined,
        };
      }
      return {};
    }
  }
  const ruRange = RX.ruDateRange.exec(slice);
  if (ruRange) {
    const month = findMonthRu(ruRange[3]);
    if (month) {
      const year = Number(ruRange[4]);
      const d1 = Number(ruRange[1]);
      const d2 = Number(ruRange[2]);
      if (isValidCalendarDate(year, month, d1) && isValidCalendarDate(year, month, d2) && d2 >= d1) {
        return {
          date: { year, month, day: d1 },
          endDate: d2 !== d1 ? { year, month, day: d2 } : undefined,
        };
      }
      return {};
    }
  }
  const ruSingle = RX.ruDateSingle.exec(slice);
  if (ruSingle) {
    const month = findMonthRu(ruSingle[2]);
    const day = Number(ruSingle[1]);
    const year = Number(ruSingle[3]);
    if (month && isValidCalendarDate(year, month, day)) {
      return { date: { year, month, day } };
    }
  }
  const numMatches = [...slice.matchAll(/\b(\d{1,2})\.(\d{1,2})\.(20\d{2})\b/g)];
  if (numMatches.length > 0) {
    const first = numMatches[0];
    const d1: SecretaryDate = { year: Number(first[3]), month: Number(first[2]), day: Number(first[1]) };
    if (isValidCalendarDate(d1.year, d1.month, d1.day)) {
      let endDate: SecretaryDate | undefined;
      if (numMatches.length > 1) {
        const second = numMatches[1];
        const d2: SecretaryDate = { year: Number(second[3]), month: Number(second[2]), day: Number(second[1]) };
        const joined = RX.dateJoin.test(slice.slice(first.index! + first[0].length, second.index));
        if (!joined) return { date: d1 };
        if (
          isValidCalendarDate(d2.year, d2.month, d2.day) &&
          (d2.year > d1.year ||
            (d2.year === d1.year && (d2.month > d1.month || (d2.month === d1.month && d2.day > d1.day))))
        ) {
          endDate = d2;
        } else if (d1.day !== d2.day || d1.month !== d2.month || d1.year !== d2.year) {
          return {};
        }
      }
      return { date: d1, endDate };
    }
  }
  return {};
}

function stripDeadlineClause(text: string): string {
  const match = RX.dateDeadline.exec(text);
  return match && match.index > 0 ? text.slice(0, match.index) : match ? "" : text;
}

function parseDates(lines: string[]): { date?: SecretaryDate; endDate?: SecretaryDate } {
  for (let i = 0; i < lines.length; i++) {
    if (RX.datePriority.test(lines[i])) {
      const firstPart = stripDeadlineClause(lines[i].slice(lines[i].search(RX.datePriority)));
      const inline = extractDateFromSlice(firstPart);
      if (inline.date) return inline;
      const secondLine = lines[i + 1] && !RX.dateDeadline.test(lines[i + 1]) ? lines[i + 1] : "";
      const windowText = `${firstPart} ${secondLine}`.trim();
      if (windowText) {
        const found = extractDateFromSlice(windowText);
        if (found.date) return found;
      }
    }
  }
  const nonDeadlineLines: string[] = [];
  let deadlineContinues = false;
  for (const line of lines) {
    const continuation = deadlineContinues && /^\s*\d/.test(line);
    deadlineContinues = RX.dateDeadline.test(line) && !/\d/.test(line);
    if (continuation) continue;
    if (RX.dateDeadline.test(line)) {
      const before = stripDeadlineClause(line).trim();
      if (before) {
        const found = extractDateFromSlice(before);
        if (found.date) return found;
        nonDeadlineLines.push(before);
      }
      continue;
    }
    const found = extractDateFromSlice(line);
    if (found.date) return found;
    nonDeadlineLines.push(line);
  }
  return extractDateFromSlice(nonDeadlineLines.join(" "));
}

function isStructuredTitleStop(line: string): boolean {
  return (
    RX.titleStop.test(line) ||
    RX.titleStopExtra.test(line) ||
    RX.ruDateCrossYear.test(line) ||
    RX.ruDateCrossMonth.test(line) ||
    RX.ruDateRange.test(line) ||
    RX.ruDateSingle.test(line) ||
    RX.datePriority.test(line) ||
    RX.dateDeadline.test(line) ||
    RX.ageRange.test(line) ||
    RX.usesBirthYears.test(line) ||
    RX.singleGup.test(line) ||
    RX.singleDan.test(line) ||
    RX.hdrTul.test(line) ||
    RX.hdrWeights.test(line) ||
    RX.modelHeader.test(line)
  );
}

function parseTitle(lines: string[]): string | undefined {
  const headerIdx = lines.slice(0, 10).findIndex((l) => RX.titleHeader.test(l));
  if (headerIdx >= 0) {
    const parts: string[] = [];
    for (let i = headerIdx + 1; i < Math.min(lines.length, headerIdx + 6); i++) {
      const l = lines[i].trim();
      if (!l || isStructuredTitleStop(l) || l.length > 100) break;
      parts.push(l);
    }
    if (parts.length > 0) {
      const joined = parts.join(" ").replace(/\s+/g, " ").trim();
      if (joined.length >= 6 && joined.length <= 160) return joined;
    }
  }
  for (const line of lines.slice(0, 20)) {
    const clean = line.trim();
    if (
      clean.length >= 6 &&
      clean.length <= 140 &&
      RX.titleFallback.test(clean) &&
      !RX.titleSkip.test(clean) &&
      !isStructuredTitleStop(clean)
    ) {
      return clean;
    }
  }
  return undefined;
}

function parseDetails(lines: string[], normalized: string): RegulationDetails {
  const details: RegulationDetails = {};
  // A date may precede the explicit start clock in the same sentence.
  const withoutDates = normalized
    .replace(/\b(?:\d{1,2}\s*-\s*)?\d{1,2}\.\d{1,2}\.(?:20)?\d{2}\b/g, " ")
    .replace(/\b20\d{2}-\d{2}-\d{2}\b/g, " ")
    .replace(RX.shortDateBeforeClock, " ")
    .replace(RX.namedDateBeforeClock,
      (text, month) => findMonthRu(month) ? " " : text);
  const startMatch = RX.startTime.exec(withoutDates);
  if (startMatch) {
    const hh = startMatch[1].padStart(2, "0");
    const mm = startMatch[2].padStart(2, "0");
    details.startTime = `${hh}:${mm}`;
  }

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i];
    if (!details.venue && RX.venueLine.test(line)) {
      const combined = `${line} ${lines[i + 1] ?? ""}`;
      const afterDate = combined.replace(RX.venueAfterDate, "").replace(RX.venueBeforeStart, "").trim();
      if (afterDate.length >= 6) details.venue = afterDate.slice(0, 160);
    }
    if (!details.chiefJudge && RX.chiefJudge.test(line)) {
      const chunk = `${line} ${lines[i + 1] ?? ""}`;
      const nameMatch = RX.personFio.exec(chunk);
      if (nameMatch) details.chiefJudge = nameMatch[1];
    }
    if (!details.chiefSecretary && RX.chiefSecretary.test(line)) {
      const chunk = `${line} ${lines[i + 1] ?? ""}`;
      const nameMatch = RX.personFio.exec(chunk);
      if (nameMatch) details.chiefSecretary = nameMatch[1];
    }
    if (!details.boutFormatNote && RX.boutFormatNote.test(line)) {
      details.boutFormatNote = `${line} ${lines[i + 1] ?? ""}`.replace(/\s+/g, " ").trim().slice(0, 180);
    }
    if (!details.sparringAgeNote && RX.sparringAgeNote.test(line)) {
      details.sparringAgeNote = `${line} ${lines[i + 1] ?? ""}`.replace(/\s+/g, " ").trim().slice(0, 180);
    }
  }
  return details;
}

const gupLabel = (n: number) => `${n} ${regGrammar.gup}`;
const danLabel = (n: number) => `${n} ${regGrammar.dan}`;

function parseQualToken(token: string): [string, string] | null {
  const t = token.trim();
  if (!t) return null;
  const gupUp = RX.gupUp.exec(t);
  if (gupUp) {
    const g = Number(gupUp[1]);
    if (g >= 1 && g <= 10) return [gupLabel(g), ""];
  }
  const danUp = RX.danUp.exec(t);
  if (danUp) {
    const d = Number(danUp[1]);
    if (d >= 1 && d <= 9) return [danLabel(d), ""];
  }
  const gupRange = RX.gupRange.exec(t);
  if (gupRange) {
    const a = Number(gupRange[1]);
    const b = Number(gupRange[2]);
    const hi = Math.max(a, b);
    const lo = Math.min(a, b);
    if (hi <= 10 && lo >= 1) return [gupLabel(hi), gupLabel(lo)];
  }
  const danRange = RX.danRange.exec(t);
  if (danRange) {
    const lo = Math.min(Number(danRange[1]), Number(danRange[2]));
    const hi = Math.max(Number(danRange[1]), Number(danRange[2]));
    if (lo >= 1 && hi <= 9) return [danLabel(lo), danLabel(hi)];
  }
  const singleGup = RX.singleGup.exec(t);
  if (singleGup) {
    const g = Number(singleGup[1]);
    if (g >= 1 && g <= 10) return [gupLabel(g), gupLabel(g)];
  }
  const singleDan = RX.singleDan.exec(t);
  if (singleDan) {
    const d = Number(singleDan[1]);
    if (d >= 1 && d <= 9) return [danLabel(d), danLabel(d)];
  }
  if (RX.blackBelt.test(t)) return [danLabel(1), ""];
  if (RX.colorBelt.test(t)) return [gupLabel(10), gupLabel(1)];
  return null;
}

function parseQualBuckets(line: string): [string, string][] {
  const parts = line.split(/[,;]|\.(?=\s*\d)/);
  const buckets: [string, string][] = [];
  for (const part of parts) {
    const q = parseQualToken(part);
    if (q) buckets.push(q);
  }
  return buckets;
}

function countValidWeights(text: string): number {
  const cleaned = text.replace(RX.weightOpenStrip, "");
  const nums: number[] = [];
  for (const m of cleaned.matchAll(RX.weightNum)) {
    const n = Number(m[1].replace(",", "."));
    if (n >= 16 && n <= 130 && !nums.includes(n)) nums.push(n);
  }
  return nums.length;
}

function isWeightParen(p: string): boolean {
  if (RX.ageRange.test(p) || RX.usesBirthYears.test(p) || RX.agePlus.test(p)) return false;
  if (RX.weightParenExclude.test(p)) return false;
  return RX.weightParenInclude.test(p) || countValidWeights(p) >= 2;
}

function parseWeights(line: string): string {
  const parens = [...line.matchAll(/\(([^)]+)\)/g)].map((m) => m[1]);
  const weightParen = parens.find(isWeightParen);
  const target = weightParen ?? line.replace(/\([^)]*\)/g, " ");
  if (!weightParen && !RX.weightTrigger.test(target)) {
    return "";
  }
  const cleaned = target.replace(RX.weightOpenStrip, "");
  const nums: number[] = [];
  for (const m of cleaned.matchAll(RX.weightNum)) {
    const n = Number(m[1].replace(",", "."));
    if (n >= 16 && n <= 130 && !nums.includes(n)) nums.push(n);
  }
  const sorted = nums.sort((a, b) => a - b);
  return sorted.length >= 2 ? sorted.join("; ") : sorted.length === 1 && RX.weightDo.test(cleaned) ? String(sorted[0]) : "";
}

function parseAges(line: string, refYear: number): [string, string][] {
  const results: [string, string][] = [];
  const ageRange = RX.ageRange.exec(line);
  if (ageRange) {
    const a1 = Number(ageRange[1]);
    const a2 = Number(ageRange[2]);
    if (a1 >= 4 && a2 <= 80 && a1 <= a2) return [[String(a1), String(a2)]];
  }
  const agePlus = RX.agePlus.exec(line);
  if (agePlus) {
    const a1 = Number(agePlus[1] ?? agePlus[2]);
    if (a1 >= 14 && a1 <= 80) return [[String(a1), ""]];
  }

  const bornOlder = RX.bornOlder.exec(line);
  if (bornOlder) {
    const y = Number(bornOlder[1]);
    const age = Math.max(4, refYear - y);
    if (age <= 80) return [[String(age), ""]];
  }

  const bornList = RX.bornList.exec(line);
  if (bornList) {
    const years = [...bornList[1].matchAll(/(?:19|20)\d{2}/g)].map((m) => Number(m[0]));
    if (years.length >= 2) {
      const minY = Math.min(...years);
      const maxY = Math.max(...years);
      const a1 = Math.max(4, refYear - maxY);
      const a2 = Math.max(a1, refYear - minY);
      if (a2 <= 80) return [[String(a1), String(a2)]];
    }
  }

  for (const m of line.matchAll(/\b(19\d{2}|20\d{2})\s*-\s*(19\d{2}|20\d{2})\b/g)) {
    const y1 = Number(m[1]);
    const y2 = Number(m[2]);
    const minY = Math.min(y1, y2);
    const maxY = Math.max(y1, y2);
    const a1 = Math.max(4, refYear - maxY);
    const a2 = Math.max(a1, refYear - minY);
    if (a2 <= 80) results.push([String(a1), String(a2)]);
  }
  // Also capture standalone single birth years on the same line (e.g. "2016-2017, 2014-2015, 2013").
  const withoutRanges = line.replace(/\b(?:19|20)\d{2}\s*-\s*(?:19|20)\d{2}\b/g, "");
  for (const m of withoutRanges.matchAll(new RegExp(P.singleBorn, "gi"))) {
    const age = Math.max(4, refYear - Number(m[1]));
    if (age <= 80) results.push([String(age), String(age)]);
  }
  return results;
}

function detectSexes(line: string): ("M" | "F")[] {
  const low = line.toLowerCase();
  const hasM = RX.sexM.test(low);
  const hasF = RX.sexF.test(low);
  if (hasM && hasF) return ["M", "F"];
  if (hasM) return ["M"];
  if (hasF) return ["F"];
  return [];
}

function detectDisciplines(line: string): { mode: "individual" | "team" | "pair"; discipline: string }[] {
  const low = line.toLowerCase();
  const found: { mode: "individual" | "team" | "pair"; discipline: string }[] = [];
  const isTeam = RX.teamWord.test(low);
  if (RX.discTraditional.test(low)) found.push({ mode: "pair", discipline: PROG.traditional });
  if (RX.discFullLight.test(low)) found.push({ mode: "individual", discipline: PROG.fullLight });
  if (RX.discLightLow.test(low)) found.push({ mode: "individual", discipline: PROG.lightLow });
  if (RX.discSparring.test(low) && !RX.discFullLight.test(low) && !RX.discLightLow.test(low)) {
    found.push({ mode: isTeam ? "team" : "individual", discipline: PROG.sparring });
  }
  if (RX.discTul.test(low)) found.push({ mode: isTeam ? "team" : "individual", discipline: PROG.tul });
  if (RX.discBreaking.test(low)) found.push({ mode: "individual", discipline: PROG.breaking });
  if (RX.discPower.test(low)) found.push({ mode: "individual", discipline: PROG.powerMeter });
  if (RX.discChildPower.test(low)) found.push({ mode: "individual", discipline: PROG.childPower });
  if (RX.discSpecial.test(low)) found.push({ mode: "individual", discipline: PROG.specialTechnique });
  return found;
}

function parseAttemptsFromParens(line: string): string {
  const m = /\(([1-9](?:\s*,\s*[1-9])*)\)\s*\*/.exec(line);
  if (!m) return "";
  const count = m[1].split(",").filter((s) => s.trim()).length;
  return String(Math.min(5, Math.max(1, count)));
}

function mergeBrokenLines(rawLines: string[]): string[] {
  const merged: string[] = [];
  for (let i = 0; i < rawLines.length; i++) {
    const cur = rawLines[i];
    const next = rawLines[i + 1];
    if (next && RX.splitJunior.test(cur) && RX.splitJuniorTail.test(next)) {
      merged.push(`${cur}${next}`);
      i++;
    } else if (next && /\b\d+\s*$/.test(cur) && RX.splitQualTail.test(next)) {
      merged.push(`${cur} ${next}`);
      i++;
    } else {
      merged.push(cur);
    }
  }
  return merged;
}

/** Parse Russian/English ITF/MFT tournament regulation text into ChampTKD settings & category scheme rows. */
export function parseRegulationText(
  rawText: string,
  options?: { fromPdf?: boolean; yearOverride?: number },
): ParsedRegulation {
  const normalized = normalizeText(rawText);
  const lines = mergeBrokenLines(
    normalized
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean),
  );

  const warnings: ParsedRegulation["warnings"] = [];
  if (options?.fromPdf && normalized.trim().length < 40) {
    warnings.push("scannedPdf");
  }

  const name = parseTitle(lines);
  const { date, endDate } = parseDates(lines);
  const refYear = options?.yearOverride ?? date?.year ?? new Date().getFullYear();
  const details = parseDetails(lines, normalized);

  const usesBirthYears = RX.usesBirthYears.test(normalized);
  let ageRule: ParsedRegulation["ageRule"];
  if (RX.ageByYear.test(normalized) || usesBirthYears) {
    ageRule = "ByYear";
  } else if (RX.ageFullYears.test(normalized)) {
    ageRule = "FullYearsOnDate";
  } else if (RX.ageItfMinus.test(normalized)) {
    ageRule = "ItfMinusOne";
  }

  let tiedThird: ParsedRegulation["tiedThird"];
  if (RX.thirdTwo.test(normalized)) {
    tiedThird = "ShareTwoBronzes";
  } else if (RX.thirdReround.test(normalized)) {
    tiedThird = "Reround";
  }

  let separation: ParsedRegulation["separation"];
  if (RX.sepClubRegion.test(normalized)) separation = "ClubAndRegion";
  else if (RX.sepClub.test(normalized)) separation = "Club";
  else if (RX.sepRegion.test(normalized)) separation = "Region";
  else if (RX.sepCoach.test(normalized)) separation = "Coach";

  const dayPlanPatch: Partial<SecretaryDayPlan> = {};
  if (details.startTime) {
    const [hh] = details.startTime.split(":").map(Number);
    dayPlanPatch.start = details.startTime;
    if (hh >= 16) {
      warnings.push("lateStartTime");
    }
  }

  const twoTulLines = lines.filter((line) => RX.twoTuls.test(line));
  const hasScopedTwoTuls = twoTulLines.length > 0 && twoTulLines.some((line) => RX.twoTulsScoped.test(line));
  const tulsCount = twoTulLines.length > 0 && !hasScopedTwoTuls ? "2" : "1";
  if (hasScopedTwoTuls) {
    warnings.push("ambiguousTulsCount");
  }
  const categoryRows: string[][] = [];
  const seenKeys = new Set<string>();

  const weightDiscs = new Set([PROG.sparring, PROG.fullLight, PROG.lightLow]);
  const attemptDiscs = new Set([PROG.breaking, PROG.powerMeter, PROG.childPower, PROG.specialTechnique]);

  const pushRow = (params: {
    mode: "individual" | "team" | "pair";
    sex: "M" | "F";
    ages: [string, string];
    qual: [string, string];
    discipline: string;
    weights?: string;
    format?: "standard" | "festival";
    tuls?: "1" | "2";
    attempts?: string;
    labelSuffix?: string;
  }) => {
    const needsWeights = params.mode === "individual" && weightDiscs.has(params.discipline);
    const isTul = params.discipline === PROG.tul;
    const isAttemptDisc = attemptDiscs.has(params.discipline);
    const ageLabel = params.ages[1] ? `${params.ages[0]}-${params.ages[1]} ${regGrammar.yearsSuffix}` : `${params.ages[0]}+`;
    const sexLabel = params.sex === "M" ? regGrammar.maleShort : regGrammar.femaleShort;
    const qualLabel = params.qual[0]
      ? `, ${params.qual[0]}${params.qual[1] === "" ? "+" : params.qual[1] !== params.qual[0] ? `-${params.qual[1]}` : ""}`
      : "";
    const suffix = params.labelSuffix ? ` (${params.labelSuffix})` : "";
    const rowName = `${params.discipline}, ${sexLabel} ${ageLabel}${qualLabel}${suffix}`.slice(0, 160);
    const row = [
      rowName,
      params.mode,
      params.sex,
      params.ages[0],
      params.ages[1],
      params.qual[0],
      params.qual[1],
      params.discipline,
      needsWeights ? (params.weights ?? "") : "",
      isTul && params.format === "festival" ? "festival" : "standard",
      isTul ? (params.tuls ?? tulsCount) : "1",
      isAttemptDisc ? (params.attempts ?? "") : "",
    ];
    const key = [row[1], row[2], row[3], row[4], row[5], row[6], row[7], row[8], row[9], row[11]].join("|");
    if (!seenKeys.has(key)) {
      seenKeys.add(key);
      categoryRows.push(row);
    }
  };

  const hasModelSections = RX.modelHeader.test(normalized);

  if (hasModelSections) {
    let inModel = false;
    let inStrikeLegend = false;
    let sectionFormat: "standard" | "festival" = "standard";
    let subgroupNote = false;
    let currentAges: [string, string] | null = null;
    let currentDisc: string | null = null;
    let activeSex: "M" | "F" | null = null;
    let pendingQual: [string, string] = ["", ""];
    let weightQualsSeen = new Set<string>();

    for (const line of lines) {
      if (RX.modelHeader.test(line)) {
        inModel = true;
        inStrikeLegend = false;
        sectionFormat = RX.festivalWord.test(line) ? "festival" : "standard";
        subgroupNote = false;
        currentDisc = null;
        activeSex = null;
        pendingQual = ["", ""];
        weightQualsSeen = new Set();
        continue;
      }
      if (!inModel) continue;

      if (/^(10|11)\.\s*$/i.test(line) || RX.footerStop.test(line)) {
        inModel = false;
        continue;
      }

      if (RX.strikeLegendStart.test(line)) {
        inStrikeLegend = true;
        continue;
      }
      if (inStrikeLegend) {
        if (RX.strikeLegendEnd.test(line)) {
          inStrikeLegend = false;
        } else {
          continue;
        }
      }

      if (RX.subgroupNote.test(line)) {
        subgroupNote = true;
        continue;
      }
      if (RX.ignoreNote.test(line)) {
        continue;
      }

      if (RX.hdrTul.test(line)) {
        currentDisc = PROG.tul;
        subgroupNote = false;
        activeSex = null;
        pendingQual = ["", ""];
        continue;
      }
      if (RX.hdrWeights.test(line)) {
        currentDisc = PROG.sparring;
        activeSex = null;
        pendingQual = ["", ""];
        weightQualsSeen = new Set();
        continue;
      }
      if (RX.hdrPower.test(line)) {
        currentDisc = PROG.powerMeter;
        activeSex = null;
        pendingQual = ["", ""];
        continue;
      }
      if (RX.hdrBreaking.test(line)) {
        currentDisc = PROG.breaking;
        activeSex = null;
        pendingQual = ["", ""];
        continue;
      }

      const lineAges = parseAges(line, refYear);
      const lineSexes = detectSexes(line);
      if (lineAges.length === 1 && lineSexes.length === 2 && !/\(\d/.test(line)) {
        currentAges = lineAges[0];
        activeSex = null;
        pendingQual = ["", ""];
        weightQualsSeen = new Set();
        continue;
      }

      if (lineSexes.length === 1 && lineAges.length === 0 && parseQualBuckets(line).length === 0 && !parseWeights(line)) {
        activeSex = lineSexes[0];
        pendingQual = ["", ""];
        weightQualsSeen = new Set();
        continue;
      }

      if (!currentDisc) continue;

      if (currentDisc === PROG.tul && currentAges) {
        const tulEx = RX.tulExercises.exec(line);
        if (tulEx && activeSex) {
          const n = Number(tulEx[1]);
          const danQual: [string, string] =
            n === 12
              ? pendingQual[0] === gupLabel(2)
                ? [gupLabel(2), danLabel(1)]
                : [danLabel(1), danLabel(1)]
              : n === 15
                ? [danLabel(2), danLabel(2)]
                : n === 18
                  ? [danLabel(3), danLabel(3)]
                  : [danLabel(4), ""];
          pushRow({
            mode: "individual",
            sex: activeSex,
            ages: currentAges,
            qual: danQual,
            discipline: PROG.tul,
            format: "standard",
            labelSuffix: `${n} ${regGrammar.exShort}`,
          });
          continue;
        }
        const buckets = parseQualBuckets(line);
        if (buckets.length > 0 && activeSex) {
          if (buckets.length === 1 && sectionFormat === "standard") {
            pendingQual = buckets[0];
          } else {
            for (const q of buckets) {
              const isBlack = RX.danWord.test(q[0]);
              pushRow({
                mode: "individual",
                sex: activeSex,
                ages: currentAges,
                qual: q,
                discipline: PROG.tul,
                format: (sectionFormat === "festival" || subgroupNote) && !isBlack ? "festival" : "standard",
              });
            }
          }
        }
        continue;
      }

      if (currentDisc === PROG.sparring && currentAges) {
        const weights = parseWeights(line);
        const buckets = parseQualBuckets(line);
        if (lineSexes.length === 1) {
          activeSex = lineSexes[0];
          weightQualsSeen = new Set();
        }
        if (buckets.length > 0 && !weights) {
          const qKey = buckets[0].join("|");
          if (activeSex === null) {
            activeSex = "M";
          } else if (lineSexes.length === 0 && weightQualsSeen.has(qKey)) {
            activeSex = "F";
            weightQualsSeen = new Set();
          }
          weightQualsSeen.add(qKey);
          pendingQual = buckets[0];
          continue;
        }
        if (weights) {
          const q = buckets[0] ?? pendingQual;
          const qKey = q.join("|");
          if (activeSex === null) {
            activeSex = "M";
          } else if (buckets.length > 0 && lineSexes.length === 0 && weightQualsSeen.has(qKey)) {
            activeSex = "F";
            weightQualsSeen = new Set();
          }
          if (qKey) weightQualsSeen.add(qKey);
          pushRow({
            mode: "individual",
            sex: activeSex,
            ages: currentAges,
            qual: q,
            discipline: PROG.sparring,
            weights,
            format: "standard",
          });
        }
        continue;
      }

      if (currentDisc === PROG.powerMeter || currentDisc === PROG.breaking) {
        const sexes: ("M" | "F")[] = lineSexes.length > 0 ? lineSexes : activeSex ? [activeSex] : [];
        if (sexes.length === 0) continue;
        const agesList = lineAges.length > 0 ? lineAges : currentAges ? [currentAges] : [];
        if (agesList.length === 0) continue;
        const buckets = parseQualBuckets(line);
        const quals: [string, string][] = buckets.length > 0 ? buckets : [["", ""]];
        const attempts = parseAttemptsFromParens(line) || (currentDisc === PROG.breaking ? "5" : "");
        for (const sex of sexes) {
          for (const ages of agesList) {
            for (const qual of quals) {
              pushRow({
                mode: "individual",
                sex,
                ages,
                qual,
                discipline: currentDisc,
                attempts,
              });
            }
          }
        }
      }
    }
  } else {
    const festival = RX.festivalWord.test(normalized);
    let currentAges: [string, string] | null = null;
    let currentSexes: ("M" | "F")[] = [];
    let currentQual: [string, string] = ["", ""];

    for (const line of lines) {
      const ages = parseAges(line, refYear);
      if (ages.length > 0) currentAges = ages[0];

      const lineSexes = detectSexes(line);
      if (lineSexes.length > 0) currentSexes = lineSexes;

      const lineQuals = parseQualBuckets(line);
      if (lineQuals.length > 0) currentQual = lineQuals[0];

      if (!currentAges) continue;

      const weights = parseWeights(line);
      let discs = detectDisciplines(line);
      if (discs.length === 0 && weights) {
        discs = [{ mode: "individual", discipline: PROG.sparring }];
      }
      if (discs.length === 0) continue;

      const sexes = lineSexes.length > 0 ? lineSexes : currentSexes.length > 0 ? currentSexes : (["M", "F"] as const);
      const quals = lineQuals.length > 0 ? lineQuals : [currentQual];

      for (const { mode, discipline } of discs) {
        for (const sex of sexes) {
          for (const qual of quals) {
            pushRow({
              mode,
              sex,
              ages: currentAges,
              qual,
              discipline,
              weights,
              format: discipline === PROG.tul && festival ? "festival" : "standard",
              tuls: discipline === PROG.tul && RX.twoTuls.test(line) && !RX.twoTulsScoped.test(line) ? "2" : undefined,
              attempts: parseAttemptsFromParens(line),
            });
          }
        }
      }
    }
  }

  // Remove overlapping stale sub-range PowerMeter rows when a broader junior row
  // (e.g. 14-17 yrs, 10-1 gup) covers the same sex and age span.
  const broadPowerRanges = categoryRows
    .filter((r) => r[7] === PROG.powerMeter && r[3] && r[4] && Number(r[4]) - Number(r[3]) >= 3)
    .map((r) => ({ sex: r[2], from: Number(r[3]), to: Number(r[4]) }));
  if (broadPowerRanges.length > 0) {
    for (let i = categoryRows.length - 1; i >= 0; i--) {
      const r = categoryRows[i];
      if (r[7] !== PROG.powerMeter || !r[3] || !r[4]) continue;
      const aFrom = Number(r[3]);
      const aTo = Number(r[4]);
      const subsumed = broadPowerRanges.some(
        (b) => b.sex === r[2] && aFrom >= b.from && aTo <= b.to && (aFrom !== b.from || aTo !== b.to),
      );
      if (subsumed) categoryRows.splice(i, 1);
    }
  }

  // Fill missing younger female PowerMeter age gaps when a regulation table omits them
  // (e.g. boys list 2019-2021, 2017-2018 while girls table starts at 2016-2017).
  const fPowerRows = categoryRows.filter((r) => r[7] === PROG.powerMeter && r[2] === "F");
  const mPowerRows = categoryRows.filter((r) => r[7] === PROG.powerMeter && r[2] === "M");
  if (fPowerRows.length > 0 && mPowerRows.length > 0) {
    const fMinAge = Math.min(...fPowerRows.map((r) => Number(r[3])).filter((n) => Number.isFinite(n) && n > 0));
    if (Number.isFinite(fMinAge)) {
      for (const mRow of mPowerRows) {
        const mFrom = Number(mRow[3]);
        const mTo = mRow[4] ? Number(mRow[4]) : mFrom;
        if (Number.isFinite(mFrom) && mFrom < fMinAge) {
          const gapTo = Math.min(mTo, fMinAge - 1);
          pushRow({
            mode: "individual",
            sex: "F",
            ages: [String(mFrom), String(gapTo)],
            qual: [mRow[5], mRow[6]],
            discipline: PROG.powerMeter,
            attempts: mRow[11],
          });
        }
      }
    }
  }

  if (categoryRows.length === 0) {
    warnings.push("noCategories");
  }
  if (categoryRows.some((r) => r[1] === "individual" && weightDiscs.has(r[7]) && !r[8])) {
    warnings.push("missingWeights");
  }

  const missing: MissingField[] = [];
  if (!name) missing.push("name");
  if (!date) missing.push("date");
  if (!ageRule) missing.push("ageRule");
  if (!tiedThird) missing.push("tiedThird");
  if (!separation) missing.push("separation");
  if (categoryRows.length === 0) missing.push("categories");

  return {
    name,
    date,
    endDate,
    ageRule,
    tiedThird,
    separation,
    dayPlanPatch: Object.keys(dayPlanPatch).length > 0 ? dayPlanPatch : undefined,
    details,
    categoryRows,
    categoryRules: categoryRows.length > 0 ? serializeCategoryRules(categoryRows) : "",
    missing,
    warnings,
    rawTextLength: normalized.trim().length,
  };
}
