"""Exercise the real secretary UI with an isolated, deterministic desktop bridge."""


def run(page, url):
    page.set_viewport_size({"width": 1024, "height": 600})
    page.goto(url + "/?scene=secretary-journey#/secretary")

    def press(label):
        page.get_by_role("button", name=label, exact=True).click()

    press("Загрузить пример")
    press("Сформировать группы")
    press("Распределить по коврам")
    save = "Провести жеребьёвку и сохранить"
    press(save)
    page.get_by_role("alert").filter(has_text="уже существует").wait_for()
    assert not page.get_by_role("button", name="Открыть ковёр", exact=True).count()
    assert page.get_by_role("rowheader", name="Юниоры до 60 кг", exact=True).first.is_visible()
    press(save)
    page.get_by_text("Турнир сохранён. Сетки готовы.", exact=True).wait_for()
    # A desk worker on a small laptop can narrow the list and undo the
    # filter without changing any assignment or starting the mat.
    page.get_by_text("Фильтры и форматы", exact=True).click()
    filters = page.locator(".secretary-queue-options")
    mat = filters.get_by_label("Показать ковёр")
    discipline = filters.get_by_label("Дисциплина")
    mat.select_option("1")
    discipline.select_option("sparring")
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")
    mat.select_option("0")
    assert not page.locator(".secretary-queue-filters ~ .secretary-table-wrap").first.locator("tbody tr").count()
    mat.select_option("")
    discipline.select_option("")
    filters.locator("summary").click()
    assert page.get_by_role("rowheader", name="Юниоры до 60 кг", exact=True).first.is_visible()
    press("Открыть ковёр")
    page.locator(".op-right").first.wait_for()
    for name in ("Артём Соколов", "Михаил Зорин"):
        page.get_by_text(name, exact=True).first.wait_for()
    assert page.evaluate("window.__secretaryJourney") == {
        "saveAttempts": 2, "opened": {"mat": 1, "practice": False}
    }
    print("Secretary: draft, assignment, refusal, retry, live mat and first bout OK", flush=True)
