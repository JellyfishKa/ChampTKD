import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import ru from "../locales/ru.json";
import en from "../locales/en.json";

const uiRoot = resolve(__dirname, "..");
const rustSrcDir = resolve(uiRoot, "..", "..", "src-tauri", "src");

function collectRustFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = resolve(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...collectRustFiles(full));
    } else if (entry.name.endsWith(".rs")) {
      out.push(full);
    }
  }
  return out;
}

describe("Rust-TS-Locale secretary.errors contract", () => {
  it("maps every secretary.errors.* key emitted by Rust in SecretaryScreen.tsx and both locales", () => {
    const rustKeys = new Set<string>();
    const rx = /secretary\.errors\.(\w+)/g;
    for (const file of collectRustFiles(rustSrcDir)) {
      const content = readFileSync(file, "utf8");
      for (const m of content.matchAll(rx)) {
        rustKeys.add(m[1]);
      }
    }
    expect(rustKeys.size).toBeGreaterThan(20);

    const screenSrc = readFileSync(resolve(uiRoot, "secretary", "SecretaryScreen.tsx"), "utf8");
    const setMatch = /const errorKinds = new Set\(\[([\s\S]*?)\]\);/.exec(screenSrc);
    expect(setMatch).not.toBeNull();
    const tsKeys = new Set(Array.from(setMatch![1].matchAll(/"(\w+)"/g), (m) => m[1]));

    const ruErrors = new Set(Object.keys(ru.secretary.errors));
    const enErrors = new Set(Object.keys(en.secretary.errors));

    const missingInTs = [...rustKeys].filter((k) => !tsKeys.has(k)).sort();
    const missingInRu = [...new Set([...rustKeys, ...tsKeys])].filter((k) => !ruErrors.has(k)).sort();
    const missingInEn = [...new Set([...rustKeys, ...tsKeys])].filter((k) => !enErrors.has(k)).sort();

    expect(missingInTs, "Rust error keys missing from SecretaryScreen errorKinds").toEqual([]);
    expect(missingInRu, "Error keys missing from locales/ru.json secretary.errors").toEqual([]);
    expect(missingInEn, "Error keys missing from locales/en.json secretary.errors").toEqual([]);
  });
});
