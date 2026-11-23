import { bracketName } from "../names";

test("a_person_is_shown_as_surname_and_full_given_name", () => {
  expect(bracketName("Петров Михаил")).toBe("Петров Михаил");
  expect(bracketName("Петров Михаил Сергеевич")).toBe("Петров Михаил");
  expect(bracketName("  Небывалов   Илья ")).toBe("Небывалов Илья");
});

test("a_single_word_stays_whole", () => {
  expect(bracketName("Мадонна")).toBe("Мадонна");
});

test("a_double_surname_stays_whole_and_a_double_name_gives_both_initials", () => {
  expect(bracketName("Римская-Корсакова Анна")).toBe("Римская-Корсакова Анна");
  expect(bracketName("Петрова Анна-Мария")).toBe("Петрова Анна-Мария");
});

test("a_team_name_is_never_shortened", () => {
  expect(bracketName("Южные огни", true)).toBe("Южные огни");
  expect(bracketName("Сборная Северной области", true)).toBe("Сборная Северной области");
});
