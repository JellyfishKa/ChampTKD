import { fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../i18n";
import ThemeSwitch from "../components/ThemeSwitch";
import { initTheme } from "../lib/theme";

beforeAll(async () => {
  await initI18n("ru");
});

beforeEach(() => {
  localStorage.clear();
  initTheme();
});

test("toggles between light and dark theme and persists to localStorage", () => {
  render(<ThemeSwitch />);
  expect(document.documentElement.dataset.theme).toBe("light");
  const button = screen.getByRole("button", { name: "Включить тёмную тему" });
  fireEvent.click(button);
  expect(document.documentElement.dataset.theme).toBe("dark");
  expect(localStorage.getItem("champtkd.theme")).toBe("dark");

  fireEvent.click(screen.getByRole("button", { name: "Включить светлую тему" }));
  expect(document.documentElement.dataset.theme).toBe("light");
  expect(localStorage.getItem("champtkd.theme")).toBe("light");
});
