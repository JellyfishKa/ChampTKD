"""Run one isolated mobile judge at a time against the local synthetic fixture server."""
import re

from playwright.sync_api import expect


def run(page, url):
    """Cover both pads, conflicting/retried presses, call-sheet roles and a refused join."""
    original_size = page.viewport_size
    page.set_viewport_size({"width": 360, "height": 640})
    presses, marks = [], []
    press_url, attendance_url, join_url = (url + "/api/" + p for p in ("press", "attendance", "join"))

    def press(route):
        assert route.request.method == "POST"
        presses.append(route.request.post_data_json)
        if len(presses) == 1:
            route.fulfill(status=503, json={"error": "busy"})
        elif len(presses) == 3:
            route.fulfill(status=409, json={"error": "stale_attempt"})
        else:
            route.continue_()

    def attendance(route):
        assert route.request.method == "POST"
        marks.append(route.request.post_data_json)
        if len(marks) == 1:
            route.fulfill(json={"ok": True})
        else:
            route.fulfill(status=409, json={"error": "unknown_athlete"})

    def join(route):
        route.fulfill(status=409, json={"error": "source_refused"})

    def scene(name, selector):
        page.goto(url + "/judge.html?scene=phone-" + name)
        page.locator(selector).first.wait_for()
        assert page.evaluate("document.documentElement.scrollWidth <= innerWidth"), name

    def button(label):
        return page.get_by_role("button", name=label, exact=True)

    def send(label, status=200):
        with page.expect_response(lambda r: r.url == press_url and r.status == status):
            button(label).click()
        return presses[-1]

    def check_pad():
        controls = page.locator(".jg-pad button, .jg-undo-row button")
        assert controls.evaluate_all("""buttons => buttons.every(button => {
          const r = button.getBoundingClientRect();
          return r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth
            && button.scrollWidth <= button.clientWidth;
        })"""), "A judge control is clipped or off screen at 360×640"

    page.route(press_url, press)
    page.route(attendance_url, attendance)
    try:
        scene("sparring", ".jg-pad")
        check_pad()
        first = send("+2 · КРАСНЫЙ")
        assert presses == [first, first], "The retry should reuse the original sequence and attempt"
        assert first["attempt"] == 12 and first["token"] == "demo-token"
        assert first["input"] == {"Judge": {"judge": 2, "button": {"Point": {"side": "Red", "value": 2}}}}
        refused = send("+1 · СИНИЙ", 409)
        page.get_by_text(re.compile("Сменился бой, этап или изменился источник оценок")).wait_for()
        assert refused["seq"] == first["seq"] + 1
        cancel = send("Снять 1 балл · КРАСНЫЙ")
        assert cancel["seq"] == refused["seq"] + 1 and len(presses) == 4
        assert cancel["input"] == {"Judge": {"judge": 2, "button": {"Cancel": {"side": "Red", "value": 1}}}}

        scene("tul", ".jg-pad")
        check_pad()
        for side in ("КРАСНЫЙ", "СИНИЙ"):
            expect(button("−0,5 · " + side)).to_be_disabled()
            expect(button("Отменить −0,5 · " + side)).to_be_disabled()
        for label, kind, key in [
            ("−0,2", "Tul", "B1"), ("Обнулить", "Tul", "B3"),
            ("Отменить обнуление", "TulCancel", "B3"), ("Отменить −0,2", "TulCancel", "B1"),
        ]:
            current = send(label + " · СИНИЙ")
            assert current["attempt"] == 14 and current["seq"] == presses[-2]["seq"] + 1
            assert current["input"] == {"Judge": {"judge": 5, "button": {kind: {"performer": "Blue", "button": key}}}}
        assert len(presses) == 8

        scene("callsheet", ".jg-cs-name-btn")
        for label in ("Найден", "Отсутствует"):
            with page.expect_response(attendance_url):
                button(label).first.click()
        page.get_by_text(re.compile("Список изменился")).wait_for()
        assert marks == [{"key": "red-12", "status": status, "token": "demo-token"}
                         for status in ("present", "absent")]

        scene("viewer", ".jg-cs-name-btn")
        page.get_by_text(re.compile("Только просмотр")).first.wait_for()
        assert page.locator(".jg-cs-att-btn, .jg-pad").count() == 0
        athlete = button("Соколов Д. А.")
        athlete.click()
        dialog = page.get_by_role("dialog")
        expect(dialog).to_contain_text("Иванов А.П.")
        page.keyboard.press("Tab")
        expect(dialog.get_by_role("button", name="Закрыть")).to_be_focused()
        page.keyboard.press("Escape")
        expect(athlete).to_be_focused()
        page.get_by_role("tab", name="Вызов").focus()
        page.keyboard.press("ArrowRight")
        expect(page.get_by_role("tab", name="Сетка")).to_have_attribute("aria-selected", "true")
        assert len(marks) == 2 and len(presses) == 8

        scene("join", ".jg-role-grid")
        page.route(join_url, join)
        page.get_by_label("PIN-код").fill("4829")
        button("Подключиться").click()
        page.get_by_text(re.compile("Не удалось включить пульт на телефоне")).wait_for()
        expect(page.locator(".jg-alert")).to_be_in_viewport(ratio=1)
        expect(button("Подключиться")).to_be_enabled()
        assert page.locator(".jg-pad").count() == 0
        print("Phone 360x640: sparring, Tul, retry, stale press, attendance, viewer and refused join OK", flush=True)
    finally:
        page.unroute(press_url, press)
        page.unroute(attendance_url, attendance)
        page.unroute(join_url, join)
        if original_size:
            page.set_viewport_size(original_size)
