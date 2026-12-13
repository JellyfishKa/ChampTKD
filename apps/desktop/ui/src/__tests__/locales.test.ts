import ru from "../locales/ru.json";
import en from "../locales/en.json";
import phoneRu from "../locales/judge-ru.json";
import phoneEn from "../locales/judge-en.json";

function strings(source: object, prefix = ""): Map<string, string> {
  const values = new Map<string, string>();
  for (const [key, value] of Object.entries(source)) {
    const path = prefix + key;
    if (typeof value === "string") values.set(path, value);
    else if (value && typeof value === "object") {
      for (const entry of strings(value, path + ".")) values.set(...entry);
    } else throw new Error("Invalid translation at " + path);
  }
  return values;
}

const parameters = (message: string) => (message.match(/\{+\w+\}+/g) ?? []).sort();

for (const [name, russian, english] of [
  ["desktop", ru, en],
  ["phone", phoneRu, phoneEn],
] as const) {
  const left = strings(russian);
  const right = strings(english);
  test(name + " has matching Russian and English keys and placeholders", () => {
    expect([...left.keys()].sort()).toEqual([...right.keys()].sort());
    for (const [key, value] of left) {
      expect(parameters(right.get(key)!), key).toEqual(parameters(value));
    }
  });

  test(name + " has no empty labels or outdated panel names", () => {
    for (const locale of [left, right]) {
      for (const [key, value] of locale) {
        expect(value.trim(), key).not.toBe("");
        expect(value, key).not.toMatch(/рачок|рачк[а-яё]+|прибор[а-яё]*|rachok/i);
      }
    }
  });
}

test("a missing key throws in test builds", async () => {
  const { initI18n } = await import("../i18n");
  const i18n = (await import("i18next")).default;
  await initI18n("ru");
  expect(() => i18n.t("no.such.key")).toThrow(/Missing translation key/);
});
