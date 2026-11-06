import ru from "../locales/ru.json";
import en from "../locales/en.json";

const keys = (o: object, p = ""): string[] =>
  Object.entries(o).flatMap(([k, v]) =>
    typeof v === "object" ? keys(v, `${p}${k}.`) : [`${p}${k}`],
  );

test("ru and en have identical key sets", () => {
  expect(keys(ru).sort()).toEqual(keys(en).sort());
});

test("no empty translations", () => {
  for (const o of [ru, en]) {
    for (const k of keys(o)) {
      expect(k.split(".").reduce((a: any, p) => a[p], o)).not.toBe("");
    }
  }
});

test("a missing key throws in test builds", async () => {
  const { initI18n } = await import("../i18n");
  const i18n = (await import("i18next")).default;
  await initI18n("ru");
  expect(() => i18n.t("no.such.key")).toThrow(/Missing translation key/);
});
