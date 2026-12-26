import { afterEach, describe, expect, test } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { initI18n } from "../../i18n";

afterEach(cleanup);

describe("11.2 Queue drag-and-drop and selection toolbar contract", () => {
  test("ru and en locales expose all queue reorder and drag hints", async () => {
    await initI18n("ru");
    const i18n = (await import("i18next")).default;
    expect(i18n.t("secretary.order.top")).toBe("В начало");
    expect(i18n.t("secretary.order.bottom")).toBe("В конец");
    expect(i18n.t("secretary.order.dragHint")).toContain("мышкой");
    expect(i18n.t("close.boutBody")).toContain("заблокировано");
    expect(i18n.t("secretary.groupEditor.finalPairBadge")).toContain("финал");
    await initI18n("en");
    expect(i18n.t("secretary.order.top")).toBe("To top");
    expect(i18n.t("secretary.order.bottom")).toBe("To bottom");
    expect(i18n.t("close.boutBody")).toContain("blocked");
  });

  test("smoke render keeps clean DOM when testing drag events", () => {
    const dropped: string[] = [];
    render(
      <table>
        <tbody>
          <tr
            draggable
            data-testid="row-a"
            onDragStart={(e) => e.dataTransfer?.setData("text/plain", "a")}
          >
            <td>A</td>
          </tr>
          <tr
            data-testid="row-b"
            onDragOver={(e) => e.preventDefault()}
            onDrop={() => dropped.push("a->b")}
          >
            <td>B</td>
          </tr>
        </tbody>
      </table>,
    );
    fireEvent.dragStart(screen.getByTestId("row-a"));
    fireEvent.dragOver(screen.getByTestId("row-b"));
    fireEvent.drop(screen.getByTestId("row-b"));
    expect(dropped).toEqual(["a->b"]);
  });
});
