import { describe, expect, it } from "vitest";
import { parseCategoryRules } from "../CategorySchemeEditor";
import { extractDocxText, extractPdfText, parseRegulationText } from "../regulationParser";

/** Build a minimal uncompressed ZIP archive containing word/document.xml for testing extractDocxText. */
function makeStoredDocx(xml: string): ArrayBuffer {
  const enc = new TextEncoder();
  const name = enc.encode("word/document.xml");
  const data = enc.encode(xml);
  const localLen = 30 + name.length + data.length;
  const cdLen = 46 + name.length;
  const buf = new ArrayBuffer(localLen + cdLen + 22);
  const view = new DataView(buf);
  const bytes = new Uint8Array(buf);

  // Local file header
  view.setUint32(0, 0x04034b50, true);
  view.setUint16(4, 20, true);
  view.setUint16(8, 0, true); // stored
  view.setUint32(18, data.length, true);
  view.setUint32(22, data.length, true);
  view.setUint16(26, name.length, true);
  bytes.set(name, 30);
  bytes.set(data, 30 + name.length);

  // Central directory header
  const cd = localLen;
  view.setUint32(cd, 0x02014b50, true);
  view.setUint16(cd + 4, 20, true);
  view.setUint16(cd + 6, 20, true);
  view.setUint16(cd + 10, 0, true);
  view.setUint32(cd + 20, data.length, true);
  view.setUint32(cd + 24, data.length, true);
  view.setUint16(cd + 28, name.length, true);
  view.setUint32(cd + 42, 0, true);
  bytes.set(name, cd + 46);

  // End of central directory
  const eocd = localLen + cdLen;
  view.setUint32(eocd, 0x06054b50, true);
  view.setUint16(eocd + 8, 1, true);
  view.setUint16(eocd + 10, 1, true);
  view.setUint32(eocd + 12, cdLen, true);
  view.setUint32(eocd + 16, cd, true);
  return buf;
}

describe("regulationParser", () => {
  it("extracts title, dates, rules and categories from a generic Russian regulation", () => {
    const sample = `
ПОЛОЖЕНИЕ
Чемпионат и Первенство Республики Мордовия по тхэквондо ИТФ
Даты проведения: 21-22 декабря 2026 года. Начало соревнований в 09:30.
Возраст участников определяется по году рождения.
Во всех категориях присуждаются два третьих места (без боя за 3 место).
Жеребьёвка проводится с разведением спортсменов по клубам и регионам.

Юниоры 14-15 лет
Туль: 10-7 гып
Спарринг 4-1 гуп вес: до 45, 50, 55, 60, 65 кг

Юниорки 14-15 лет
Спарринг 1-3 дан: до 45, 50, 55, 60 кг
`;
    const parsed = parseRegulationText(sample);
    expect(parsed.name).toContain("Чемпионат и Первенство");
    expect(parsed.date).toEqual({ year: 2026, month: 12, day: 21 });
    expect(parsed.endDate).toEqual({ year: 2026, month: 12, day: 22 });
    expect(parsed.ageRule).toBe("ByYear");
    expect(parsed.tiedThird).toBe("ShareTwoBronzes");
    expect(parsed.separation).toBe("ClubAndRegion");
    expect(parsed.dayPlanPatch?.start).toBe("09:30");
    expect(parsed.missing).toEqual([]);
    expect(parsed.categoryRows.length).toBeGreaterThanOrEqual(3);

    const roundTrip = parseCategoryRules(parsed.categoryRules);
    expect(roundTrip).not.toBeNull();
    expect(roundTrip?.length).toBe(parsed.categoryRows.length);
  });

  it("parses real MFT Russia Festival + Pervenstvo + Championship regulation structure", () => {
    const mftSample = `
РЕГЛАМЕНТИРУЮЩИЙ ДОКУМЕНТ:
Чемпионат и Первенство
Республики Мордовия
по тхэквондо МФТ
номер-код вида спорта: 1830001411Я

1. СРОКИ, ВРЕМЯ И МЕСТО ПРОВЕДЕНИЯ.
Соревнования проводятся 22 ноября 2026 г. Республика Мордовия, г. Саранск, ул. Строительная 13.
Начало соревнований 10.00

3. РУКОВОДСТВО ПОДГОТОВКОЙ И ПРОВЕДЕНИЕМ СОРЕВНОВАНИЙ.
- Главный судья соревнований – судья международной категории «А» Жуков Сергей Александрович
- Главный секретарь соревнований - судья международной категории «В» Маклаков Сергей Александрович

Первый дедлайн:
ЛДЖ принимаются до 06 ноября 2026 до 20:00

7. ПРОГРАММА СОРЕВНОВАНИЙ:
В соревнованиях по спаррингу финальный раунд отчетных категорий юниоров и взрослых 2 раунд 2 минуты. Остальные категории – один раунд.

8. МОДЕЛЬ КАТЕГОРИЙ Фестиваля ФЕДЕРАЦИИ
Юноши и девушки 2015-2016 г.р.
Туль
(ВСЕ КАТЕГОРИИ КРОМЕ ЧЕРНЫХ ПОЯСОВ ДЕЛЯТЬСЯ НА ПОДГРУППЫ ПО 3-4 ЧЕЛОВЕКА)
Юноши
10 гуп, 9 гуп, 8 гуп, 7 гуп, 6 гуп, 5 гуп. 4 гуп, 3 гуп
Девушки
10 гуп, 9 гуп, 8 гуп, 7 гуп, 6 гуп, 5 гуп. 4 гуп, 3 гуп
Весовые категории
ВНИМАНИЕ!!! К спаррингу допускаются ТОЛЬКО спортсмены, которым исполнилось полных 10 лет на день проведения мандатной комиссии!
6-5 гуп (30, 36, 42, 48, 54, св. 54)
4-3 гуп (30, 36, 42, 48, 54, св. 54)
6-5 гуп (30, 36, 42, 48, св. 48)
4-3 гуп (30, 36, 42, 48, св. 48)
Сила удара
Юноши
2019-2021, 2017-2018 г.р., (2)*
2015-2016 г.р. 6 гуп и выше (2, 4)*
Девушки
2016-2017, 2014-2015 г.р., 2013 г.р. (2)*
Юниоры
10-1 гуп - 2009-20012 г.р. (2,4)*

9. МОДЕЛЬ КАТЕГОРИЙ Первенство Федерации
Юниоры и юниорки 2009-2012 г.р.
Туль
Юниоры
1 дан и выше
Туль - 12 упражнений
Туль - 15 упражнений
Туль - 18 упражнений
Весовая категория
Юниор
ы 1 дан и выше
50 кг, 56 кг, 62 кг, 68 кг, 75 кг, 75+ кг
Юниорки 1
дан и выше
45 кг, 50 кг, 55 кг, 60 кг, 65 кг, 65+ кг
Разбивание досок
Юниоры – 1 дан и выше - 2009-2012 г.р. (1,2,3,4,5)*
Юниорки – 1 дан и выше – 2009-2012 г.р. (1,2,3,4,5)*
Выполняемые удары:
1. Ап Джумак 2 доски

10. ПОДАЧА ПРОТЕСТОВ
11. ЗАЯВКИ
`;
    const parsed = parseRegulationText(mftSample);
    expect(parsed.name).toBe("Чемпионат и Первенство Республики Мордовия по тхэквондо МФТ");
    // Must pick tournament date (22 Nov 2026), NOT deadline (06 Nov 2026).
    expect(parsed.date).toEqual({ year: 2026, month: 11, day: 22 });
    expect(parsed.dayPlanPatch?.start).toBe("10:00");
    expect(parsed.ageRule).toBe("ByYear");
    expect(parsed.details.chiefJudge).toBe("Жуков Сергей Александрович");
    expect(parsed.details.chiefSecretary).toBe("Маклаков Сергей Александрович");
    expect(parsed.details.sparringAgeNote).toContain("10 лет");
    expect(parsed.details.boutFormatNote).toContain("2 раунд 2 минуты");

    // Check Festival Tul (2015-2016 in 2026 = 10-11 yrs, 8 buckets M + 8 buckets F = 16 rows)
    const festTulM = parsed.categoryRows.filter((r) => r[7] === "Туль" && r[2] === "M" && r[3] === "10" && r[9] === "festival");
    expect(festTulM.length).toBe(8);
    expect(festTulM[0][5]).toBe("10 гуп");

    // Check Festival Sparring M vs F weight separation
    const festSparM = parsed.categoryRows.find((r) => r[7] === "Спарринг" && r[2] === "M" && r[3] === "10" && r[5] === "6 гуп");
    const festSparF = parsed.categoryRows.find((r) => r[7] === "Спарринг" && r[2] === "F" && r[3] === "10" && r[5] === "6 гуп");
    expect(festSparM?.[8]).toBe("30; 36; 42; 48; 54");
    expect(festSparF?.[8]).toBe("30; 36; 42; 48");

    // Check Pervenstvo Junior Dan Tul (12/15/18 exercises -> 1/2/3 dan)
    const pervTulM = parsed.categoryRows.filter((r) => r[7] === "Туль" && r[2] === "M" && r[3] === "14" && r[4] === "17");
    expect(pervTulM.map((r) => r[5])).toEqual(["1 дан", "2 дан", "3 дан"]);

    // Check Pervenstvo Junior Sparring (handles broken "Юниор" + "ы" and "Юниорки 1" + "дан")
    const pervSparM = parsed.categoryRows.find((r) => r[7] === "Спарринг" && r[2] === "M" && r[3] === "14" && r[5] === "1 дан");
    const pervSparF = parsed.categoryRows.find((r) => r[7] === "Спарринг" && r[2] === "F" && r[3] === "14" && r[5] === "1 дан");
    expect(pervSparM?.[8]).toBe("50; 56; 62; 68; 75");
    expect(pervSparF?.[8]).toBe("45; 50; 55; 60; 65");

    // Check PowerMeter (Силомер) & Breaking (Разбивание досок)
    const powerRow = parsed.categoryRows.find((r) => r[7] === "Силомер" && r[3] === "14" && r[4] === "17");
    expect(powerRow?.[11]).toBe("2");
    const powerGirls2013 = parsed.categoryRows.find((r) => r[7] === "Силомер" && r[2] === "F" && r[3] === "13" && r[4] === "13");
    expect(powerGirls2013?.[11]).toBe("1");
    // Missing younger female PowerMeter ages (2019-2021 -> 5-7, 2018 -> 8-8) are filled from boys
    const powerGirls57 = parsed.categoryRows.find((r) => r[7] === "Силомер" && r[2] === "F" && r[3] === "5" && r[4] === "7");
    const powerGirls8 = parsed.categoryRows.find((r) => r[7] === "Силомер" && r[2] === "F" && r[3] === "8" && r[4] === "8");
    expect(powerGirls57?.[11]).toBe("1");
    expect(powerGirls8?.[11]).toBe("1");
    const breakingM = parsed.categoryRows.find((r) => r[7] === "Разбивание досок" && r[2] === "M" && r[3] === "14");
    expect(breakingM?.[11]).toBe("5");

    // Round-trip validity for CategorySchemeEditor
    const roundTrip = parseCategoryRules(parsed.categoryRules);
    expect(roundTrip).not.toBeNull();
    expect(roundTrip?.length).toBe(parsed.categoryRows.length);
  });

  it("reports missing fields and scannedPdf warning on empty PDF text", () => {
    const parsed = parseRegulationText("   ", { fromPdf: true });
    expect(parsed.warnings).toContain("scannedPdf");
    expect(parsed.warnings).toContain("noCategories");
    expect(parsed.missing).toEqual(["name", "date", "ageRule", "tiedThird", "separation", "categories"]);
  });

  it("extracts text from a minimal .docx buffer", async () => {
    const xml = `<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Кубок Поволжья 2026</w:t></w:r></w:p><w:p><w:r><w:t>15.11.2026</w:t></w:r></w:p></w:body></w:document>`;
    const text = await extractDocxText(makeStoredDocx(xml));
    expect(text).toContain("Кубок Поволжья 2026");
    expect(text).toContain("15.11.2026");
  });

  it("decodes Type0 ToUnicode CMap text from PDF streams", async () => {
    const cmap = `/CIDInit /ProcSet findresource begin
begincmap
1 begincodespacerange
<0000> <FFFF>
endcodespacerange
1 beginbfrange
<0001> <0004> <0422>
endbfrange
endcmap`;
    const pageStream = `BT /F1 12 Tf 1 0 0 1 10 700 Tm [<00010002>] TJ ET`;
    const pdf = `%PDF-1.4
1 0 obj << /Type /Page /Resources << /Font << /F1 2 0 R >> >> /Contents 4 0 R >> endobj
2 0 obj << /Type /Font /Subtype /Type0 /ToUnicode 3 0 R >> endobj
3 0 obj << /Length ${cmap.length} >> stream\n${cmap}\nendstream endobj
4 0 obj << /Length ${pageStream.length} >> stream\n${pageStream}\nendstream endobj
%%EOF`;
    const buf = new TextEncoder().encode(pdf).buffer;
    const text = await extractPdfText(buf);
    expect(text).toContain("ТУ");
  });

  it("REG-03 & REG-08: emits only explicitly parsed dayPlanPatch fields and warns on late start times", () => {
    const parsedEarly = parseRegulationText("Начало соревнований в 09:30.");
    expect(parsedEarly.dayPlanPatch).toEqual({ start: "09:30" });
    expect(parsedEarly.warnings).not.toContain("lateStartTime");

    const parsedEvening = parseRegulationText("Начало соревнований в 18:00.");
    expect(parsedEvening.dayPlanPatch).toEqual({ start: "18:00" });
    expect(parsedEvening.warnings).toContain("lateStartTime");

    const parsedNight = parseRegulationText("Начало соревнований в 21:30.");
    expect(parsedNight.dayPlanPatch).toEqual({ start: "21:30" });
    expect(parsedNight.warnings).toContain("lateStartTime");
  });

  it("REG-04: separates registration deadlines and parses cross-month and cross-year Russian date ranges", () => {
    const deadlineFirst = parseRegulationText(
      "Заявки принимаются до 06 ноября 2026 года.\nСоревнования проводятся 22 ноября 2026 г.",
    );
    expect(deadlineFirst.date).toEqual({ year: 2026, month: 11, day: 22 });

    const onlyDeadline = parseRegulationText("Заявки принимаются до 06 ноября 2026 года.");
    expect(onlyDeadline.date).toBeUndefined();

    const crossMonth = parseRegulationText("Сроки проведения: 30 ноября - 1 декабря 2026 года.");
    expect(crossMonth.date).toEqual({ year: 2026, month: 11, day: 30 });
    expect(crossMonth.endDate).toEqual({ year: 2026, month: 12, day: 1 });

    const crossYear = parseRegulationText("Сроки проведения: 30 декабря 2026 - 2 января 2027 года.");
    expect(crossYear.date).toEqual({ year: 2026, month: 12, day: 30 });
    expect(crossYear.endDate).toEqual({ year: 2027, month: 1, day: 2 });

    const crossYearShort = parseRegulationText("Сроки проведения: 30 декабря - 2 января 2027 года.");
    expect(crossYearShort.date).toEqual({ year: 2026, month: 12, day: 30 });
    expect(crossYearShort.endDate).toEqual({ year: 2027, month: 1, day: 2 });
  });

  it("REG-05: selects weight parentheticals after non-weight parentheticals and warns on missing weights", () => {
    const parsed = parseRegulationText(
      "Юниоры 14-15 лет\nСпарринг (1 дан) (до 50, 56, 62, 68, +68 кг)",
    );
    const sparring = parsed.categoryRows.find((r) => r[7] === "Спарринг");
    expect(sparring?.[8]).toBe("50; 56; 62; 68");
    expect(parsed.warnings).not.toContain("missingWeights");

    const noWeight = parseRegulationText("Юниоры 14-15 лет\nСпарринг 4-1 гуп");
    expect(noWeight.warnings).toContain("missingWeights");
  });

  it("REG-06: does not globally apply 2 tuls when the rule is scoped to a stage or group", () => {
    const scoped = parseRegulationText(
      "Финал: 2 туля.\nЮноши 12-13 лет\nТуль 10-7 гуп\nЮниоры 14-15 лет\nТуль 4-1 гуп",
    );
    expect(scoped.warnings).toContain("ambiguousTulsCount");
    const tulRows = scoped.categoryRows.filter((r) => r[7] === "Туль");
    expect(tulRows.length).toBeGreaterThanOrEqual(2);
    expect(tulRows.every((r) => r[10] === "1")).toBe(true);
  });

  it("REG-07: stops title extraction before structured date, time, or grade lines", () => {
    const parsed = parseRegulationText(
      "ПОЛОЖЕНИЕ\nКубок Волги по тхэквондо\n22 ноября 2026 года\n10:00\nЮниоры 14-15 лет 4-1 гуп",
    );
    expect(parsed.name).toBe("Кубок Волги по тхэквондо");
  });
});
describe("Audit 1.2.13 — regulation import", () => {
  it("never converts a tournament date to the start clock or a registration deadline to the event date", () => {
    for (let month = 1; month <= 12; month++) {
      for (let day = 1; day <= 28; day++) {
        const date = [day, month, 2026].map((n) => String(n).padStart(2, "0")).join(".");
        for (const prefix of ["Начало соревнований", "Дата проведения"]) {
          const result = parseRegulationText(prefix + " " + date);
          expect(result.date).toEqual({ day, month, year: 2026 });
          expect(result.dayPlanPatch).toBeUndefined();
        }
        expect(parseRegulationText("Срок подачи заявок до " + date).date).toBeUndefined();
      }
    }
  });

  it("ignores weighing and deadlines and keeps only valid clock values", () => {
    const input = "Срок подачи заявок до 12.11.2026\nВзвешивание 21.11.2026\nНачало соревнований 22.11.2026";
    expect(parseRegulationText(input).date).toEqual({ day: 22, month: 11, year: 2026 });
    expect(parseRegulationText(input).details.startTime).toBeUndefined();
    const inline = parseRegulationText(input.replace(/\n/g, ". ") + " в 09:30");
    expect(inline.date).toEqual({ day: 22, month: 11, year: 2026 });
    expect(inline.details.startTime).toBe("09:30");
    for (const clock of ["24:00", "28.12.2026", "11:61", "09:004"]) {
      expect(parseRegulationText("Начало соревнований в " + clock).details.startTime).toBeUndefined();
    }
    for (const clock of ["9.30", "09:30"]) {
      expect(parseRegulationText("Начало соревнований в " + clock).details.startTime).toBe("09:30");
    }
  });

  it("parses short numeric ranges without falling back to one day for reversed or invalid intervals", () => {
    for (const range of ["21–22.11.2026", "21.11.2026–22.11.2026"]) {
      const result = parseRegulationText("Дата проведения " + range);
      expect(result.date).toEqual({ day: 21, month: 11, year: 2026 });
      expect(result.endDate).toEqual({ day: 22, month: 11, year: 2026 });
    }
    for (const range of ["22–21 ноября 2026", "22–21.11.2026", "29–31.11.2026", "22.11.2026–21.11.2026"]) {
      expect(parseRegulationText("Дата проведения " + range).date).toBeUndefined();
    }
  });

  it.each(["Только с 3 круга два туля.", "Два туля НЕ выполняются.", "На втором этапе 2 туля."])(
    "requires confirmation of ambiguous format %s", (rule) => {
      const input = ["Юниоры 14-17 лет", "Туль: 1 дан", rule, "Девушки 12-13 лет", "Туль: 7-5 гуп"];
      const result = parseRegulationText(input.join("\n"));
      expect(result.categoryRows.map((r) => r[10])).toEqual(["1", "1"]);
      expect(result.warnings).toContain("ambiguousTulsCount");
    },
  );
});

it("keeps the event date and explicit clock separate from nearby administrative dates", () => {
  expect(parseRegulationText("Срок подачи заявок до\n15.11.2026").date).toBeUndefined();
  expect(parseRegulationText("Дата проведения 22.11.2026\nТоржественное открытие 20 ноября 2026").date?.day).toBe(22);
  for (const date of ["21–22.11.2026", "22.11", "22.11.26", "22 ноября 2026 года", "2026-11-22"]) {
    expect(parseRegulationText("Начало соревнований " + date + " в 9:30").details.startTime).toBe("09:30");
  }
});
