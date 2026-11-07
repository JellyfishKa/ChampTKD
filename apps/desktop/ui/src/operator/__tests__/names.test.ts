import { shortName } from "../names";

test("a_person_is_shown_as_surname_and_initials", () => {
  expect(shortName("Петров Михаил")).toBe("Петров М.");
  expect(shortName("Петров Михаил Сергеевич")).toBe("Петров М. С.");
  expect(shortName("  Небывалов   Илья ")).toBe("Небывалов И.");
});

test("a_single_word_stays_whole", () => {
  expect(shortName("Мадонна")).toBe("Мадонна");
});

test("a_double_surname_stays_whole_and_a_double_name_gives_both_initials", () => {
  expect(shortName("Римская-Корсакова Анна")).toBe("Римская-Корсакова А.");
  expect(shortName("Петрова Анна-Мария")).toBe("Петрова А.-М.");
});

test("a_team_name_is_never_shortened", () => {
  expect(shortName("Южные огни", true)).toBe("Южные огни");
  expect(shortName("Сборная Северной области", true)).toBe("Сборная Северной области");
});
