import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

const root = join(__dirname, "..");

function sourceFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const full = join(dir, name);
    if (statSync(full).isDirectory()) {
      return name === "__tests__" || name === "locales" ? [] : sourceFiles(full);
    }
    return /\.tsx?$/.test(name) ? [full] : [];
  });
}

test("no Cyrillic text in source files outside locales and tests", () => {
  const offenders = sourceFiles(root).filter((f) => /[Ѐ-ӿ]/.test(readFileSync(f, "utf8")));
  expect(offenders).toEqual([]);
});
