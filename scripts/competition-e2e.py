"""Run against the production WebView UI with synthetic Tauri and phone data only."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys

sys.dont_write_bytecode = True
from urllib.request import urlopen
from time import sleep
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parents[1]
SIZES = [(1024, 600), (1093, 614), (1280, 720), (1366, 768), (1536, 864)]
MEASURE = """() => {
 const visible = el => {
   const r = el.getBoundingClientRect();
   const x = r.left + r.width/2, y = r.top + r.height/2;
   if (!r.width || !r.height || r.left < -1 || r.right > innerWidth+1 ||
       r.top < -1 || r.bottom > innerHeight + 1) return false;
   return [r.top+2, y, r.bottom-2].every(v => el.contains(document.elementFromPoint(x,v)));
 };
 const widgets = [...document.querySelectorAll('button,a[href],summary,select,[role="button"],input[type="submit"]')]
    .filter(visible);
 const all = widgets.filter(e=> !e.matches(':disabled,[aria-disabled="true"]'));
 const actions = all.filter(e=> !e.closest('.op-division-list,.op-bracket, .op-columns .op-centre .bracket, tbody'));
 const pane = document.querySelector('.op-right');
 const toolbar = document.querySelector('.pr-tools');
 return {
   enabled: all.length, controls: actions.length,
   visible: widgets.length,
   areaPercent: Math.round(widgets.reduce((total,e) => {
     const r = e.getBoundingClientRect();
     return total + r.width*r.height;
   },0)*1000/(innerWidth*innerHeight))/10,
   toolbarHeight: Math.round(toolbar?.getBoundingClientRect().height||0),
   overflow: Math.max(document.documentElement.scrollWidth - innerWidth,0),
   timers: [...document.querySelectorAll('.op-timer')].filter(visible).length,
   pause: [...document.querySelectorAll('.op-tk-pause')].some(visible),
   rightHeight: pane?.clientHeight,
   names: actions.map(e=>(e.innerText || e.getAttribute('aria-label')||'').trim().slice(0,22))
 };
}"""


def exercise(browser, url, output, baseline):
    page = browser.new_page(locale="ru-RU")
    page.set_default_timeout(12000)
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    metrics = {}
    for scene, path, selector in [
        ("mat", "/?scene=operator", ".op-right"),
        ("manual", "/?scene=manual", ".op-right"),
        ("hardware", "/?scene=hardware", ".op-right"),
        ("secretary", "/?scene=secretary#/secretary", ".secretary-tabs"),
    ]:
        for width, height in SIZES:
            page.set_viewport_size({"width":width, "height":height})
            page.goto(url + path.replace("?scene=", f"?width={width}&scene="))
            page.locator(selector).first.wait_for()
            page.wait_for_timeout(350)
            assert page.evaluate("document.documentElement.dataset.compact") == (
                "true" if width <= 1366 or height <= 768 else "false"
            ), (scene, width)
            page.evaluate("document.activeElement?.blur()")
            page.wait_for_timeout(120)
            key = f"{scene}-{width}"
            metrics[key] = page.evaluate(MEASURE)
            print(key, {k:v for k,v in metrics[key].items() if k != "names"}, flush=True)
            if width in (1024,1366):
                page.screenshot(path=output / f"{key}.png")
    if not baseline:
        page.set_viewport_size({"width": 1024, "height": 600})
        first = page.locator(".secretary-queue-format").first
        first.wait_for()
        box = first.bounding_box()
        assert box["y"] + box["height"] <= 600, "First category settings must be visible without scrolling"
        assert "Туль" in first.inner_text(), "Tul should precede sparring even if stored out of order"
        first.click()
        dialog = page.get_by_role("dialog", name="Настройки боёв")
        dialog.wait_for()
        assert dialog.locator("input[name=categories]:checked").evaluate_all("els => els.map(el => el.value)") == ["2"]
        page.keyboard.press("Escape")
        dialog.wait_for(state="detached")
        print("Secretary: first category visible, tul before sparring and exact format preselection OK", flush=True)
        planner = page.get_by_role("region", name="Распределение по коврам", exact=True)
        assert planner.count() == 0, "Bulk mat planning must not displace the category workflow"
        documents = page.locator(".secretary-tool-groups > details").filter(has_text="Турнир, копии и экспорт")
        connection = documents.locator("summary").filter(has_text="Как подключить другой ноутбук")
        assert not connection.is_visible()
        documents.locator(":scope > summary").click()
        connection.click()
        assert connection.locator("..").get_by_role("button").first.is_visible()
        connection.click()
        documents.locator(":scope > summary").click()
        page.get_by_role("button", name="Ковры и план дня", exact=True).click()
        planner.wait_for()
        picker = planner.get_by_role("button", name="Выбрать группы")
        picker.click()
        assert picker.get_attribute("aria-expanded") == "true"
        assign = planner.get_by_role("button", name="Назначить на ковёр")
        assert assign.is_disabled()
        planner.locator(".mat-planner-list input[type=checkbox]").first.check()
        assert assign.is_enabled(), "Bulk assignment must remain usable in the day plan"
        for width, height in SIZES:
            page.set_viewport_size({"width":width, "height":height})
            page.goto(url + f"/?width={width}&scene=secretary-journey#/secretary")
            page.get_by_role("button", name="Загрузить пример", exact=True).wait_for()
            metrics[f"draft-{width}"] = page.evaluate(MEASURE)
            if width in (1024,1366):
                page.screenshot(path=output / f"draft-{width}.png")
    (output / "metrics.json").write_text(json.dumps(metrics, ensure_ascii=False, indent=2), encoding="utf-8")
    if baseline:
        return
    for key, row in metrics.items():
        assert row["overflow"] < 2, (key, row)
        if key.startswith("draft-"):
            assert row["controls"] <= 14 and row["areaPercent"] < 29, (key, row)
        if key.startswith("manual-"):
            assert row["controls"] <= 15, (key, row)
        if key.startswith("mat-"):
            assert row["controls"] <= 14, (key, row)
        if key.startswith("secretary-"):
            assert row["controls"] <= 12 and row["areaPercent"] < 26, (key, row)
        if key.startswith(("mat-", "manual-")):
            assert row["timers"] >= 4 and row["pause"], (key, row)
        if key.startswith("hardware-"):
            assert row["controls"] <= 10 and row["timers"] >= 4 and not row["pause"], (key, row)
    for scene in ("operator", "manual", "hardware"):
        page.set_viewport_size({"width": 800, "height": 540})
        page.goto(url + f"/?scene={scene}")
        page.locator(".op-right").wait_for()
        page.locator(".op-timer").first.wait_for()
        row = page.evaluate(MEASURE)
        assert row["timers"] == 4 and row["overflow"] == 0, (scene, row)
        assert row["pause"] == (scene != "hardware"), (scene, row)
        assert page.locator(".op-divisions").bounding_box()["width"] >= 390
        if scene == "manual":
            tiny_scores = page.evaluate("""() => {
                const els = [...document.querySelectorAll('.op-mini-board .board-compact :is(.board-cell, .board-mark, .board-total, .board-box)')];
                return els.filter(el => {
                    const r = el.getBoundingClientRect();
                    return r.width > 0 && r.height > 0 && parseFloat(getComputedStyle(el).fontSize) < 12;
                }).map(el => ({ cls: el.className, size: getComputedStyle(el).fontSize }));
            }""")
            assert not tiny_scores, ("UX-04 mini-board score text below 12px at 800x540", tiny_scores)
        page.screenshot(path=output / f"minimum-{scene}.png")
    page.set_viewport_size({"width": 1024, "height": 600})
    page.goto(url + "/?scene=manual")
    page.locator(".op-right").wait_for()
    page.locator(".op-timer").first.wait_for()
    occluded = page.evaluate("""async () => {
        const pane = document.querySelector('.op-right');
        const timer = document.querySelector('.op-timer');
        if (!pane || !timer) return 'missing';
        pane.scrollTop = pane.scrollHeight;
        await new Promise(r => requestAnimationFrame(r));
        timer.focus();
        await new Promise(r => requestAnimationFrame(r));
        const r = timer.getBoundingClientRect();
        const cx = r.left + r.width / 2, cy = r.top + r.height / 2;
        const hit = document.elementFromPoint(cx, cy);
        const sticky = pane.querySelector(':scope > .op-right-sticky, :scope > .op-clock-controls');
        if (sticky && hit && sticky.contains(hit)) return { reason: 'sticky-occlusion', hit: hit.outerHTML.slice(0, 120) };
        if (!hit || !timer.contains(hit)) return { reason: 'not-hit', hit: hit?.outerHTML?.slice(0, 120) ?? null };
        return null;
    }""")
    assert occluded is None, ("UX-01 focus occluded at 1024x600", occluded)
    sticky_strip = page.evaluate("""async () => {
        const pane = document.querySelector('.op-right');
        if (!pane) return 'missing-pane';
        pane.scrollTop = pane.scrollHeight;
        await new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)));
        const el = pane.querySelector('.op-sticky-score');
        if (!el) return 'missing-sticky-score';
        const r = el.getBoundingClientRect();
        const fontSize = parseFloat(getComputedStyle(el).fontSize);
        if (r.width <= 0 || r.height <= 0 || r.top < 0 || r.bottom > innerHeight) {
            return { reason: 'out-of-viewport', rect: r.toJSON() };
        }
        if (fontSize < 12) return { reason: 'font-too-small', fontSize };
        return null;
    }""")
    assert sticky_strip is None, ("UX-04 sticky score strip check failed at 1024x600", sticky_strip)
    page.evaluate("""() => {
        localStorage.setItem('champtkd.compact','0');
        localStorage.setItem('champtkd.opPaneSizes', JSON.stringify({left:460, right:620, board:460}));
    }""")
    page.goto(url + "/?scene=operator")
    page.locator(".op-right").wait_for()
    assert page.locator(".op-centre").bounding_box()["width"] >= 340
    assert page.evaluate(MEASURE)["pause"]
    page.set_viewport_size({"width": 1536, "height": 864})
    page.set_viewport_size({"width": 800, "height": 540})
    page.wait_for_timeout(120)
    assert page.evaluate("document.documentElement.dataset.compact") == "false"
    page.evaluate("localStorage.clear()")
    page.goto(url + "/?scene=operator&resize=1")
    page.locator(".op-right").wait_for()
    for width, height, mode in [(1536, 864, "false"), (800, 540, "true"), (1093, 540, "true"), (1440, 900, "false")]:
        page.set_viewport_size({"width": width, "height": height})
        page.wait_for_function("mode => document.documentElement.dataset.compact === mode", arg=mode)
        row = page.evaluate(MEASURE)
        assert row["pause"] and row["timers"] == 4 and row["overflow"] == 0, (width, height, row)
    print("Window: resize during a bout and manual layout preference OK", flush=True)
    from secretary_journey import run as secretary_journey
    secretary_journey(page, url)
    monitor_journey(page, url, output)
    from phone_journey import run as phone_journey
    phone_journey(page, url)
    page.set_viewport_size({"width": 360, "height": 640})
    for scene in ("sparring", "tul"):
        page.goto(url + "/judge.html?scene=phone-" + scene)
        page.locator(".jg-pad").first.wait_for()
        page.screenshot(path=output / f"phone-{scene}.png")
    check_languages(page, url, output)
    stage_journey(page, url, output)
    assert not errors, errors


def stage_journey(page, url, output):
    page.set_viewport_size({"width": 800, "height": 540})
    page.goto(url + "/?scene=stages#/secretary")
    tools = page.locator("details.secretary-lan").filter(has_text="Настройки боёв")
    dialog = page.get_by_role("dialog")

    def open_formats():
        if not tools.evaluate("el => el.open"):
            tools.locator("summary").first.click()
        tools.get_by_role("button", name="Настройки боёв").click()
        dialog.wait_for()

    def show_later_stage():
        # Keep the second set of controls clear of the sticky save bar on a short screen.
        fields = dialog.locator(".bout-stage .bout-fields").last
        fields.evaluate("node => node.scrollIntoView({block:'center', behavior:'instant'})")
        bottom = fields.bounding_box()
        save_bar = dialog.locator(".bout-save").bounding_box()
        assert 0 < bottom["y"] and bottom["y"] + bottom["height"] <= save_bar["y"] + 1
        assert dialog.locator(".bout-format").evaluate("el => el.scrollWidth <= el.clientWidth + 1")
    def save():
        dialog.get_by_role("button", name="Сохранить настройки").click()
        dialog.wait_for(state="detached")
        return page.evaluate("window.stageWrites.at(-1)")

    open_formats()
    # UX-02 & UX-03: sole-category draft survives unchecking/rechecking and summary stays visible at 800x540.
    first_cat = dialog.locator('input[name="categories"]:not(:disabled)').first
    first_cat.check()
    tuls_select = dialog.get_by_label("Тулей на встречу")
    tuls_select.select_option("2")
    summary_box = dialog.locator(".bout-save-summary").bounding_box()
    assert summary_box is not None and 0 <= summary_box["y"] and summary_box["y"] + summary_box["height"] <= 540, (
        "UX-03 active format summary must be visible inside 800x540 viewport",
        summary_box,
    )
    first_cat.uncheck()
    first_cat.check()
    assert tuls_select.input_value() == "2", "UX-02 draft lost after unchecking and rechecking sole category"
    dialog.get_by_role("button", name="Сбросить").click()
    assert tuls_select.input_value() == "1"
    dialog.get_by_role("button", name="Отметить все показанные").click()
    dialog.get_by_label("Другой формат на поздних этапах").check()
    dialog.get_by_label("Когда менять формат").select_option("semi")
    dialog.get_by_label("Тулей на встречу с этого этапа").select_option("2")
    show_later_stage()
    tul = {"kind": "tul", "tuls": 1, "later": {"from": "lastRounds", "count": 2, "tuls": 2}}
    assert save() == {"2": tul, "6": tul}
    open_formats()
    dialog.get_by_role("button", name="Отметить все показанные").click()
    assert dialog.get_by_label("Когда менять формат").input_value() == "semi"
    dialog.get_by_label("Дисциплина").select_option("sparring")
    dialog.get_by_role("button", name="Отметить все показанные").click()
    assert dialog.locator('input[name="categories"]:disabled').count() == 2
    dialog.get_by_label("Другой формат на поздних этапах").check()
    dialog.get_by_label("Когда менять формат").select_option("after")
    dialog.locator(".bout-stage input").first.fill("2")
    dialog.get_by_label("Раундов в бою с этого этапа").fill("2")
    dialog.get_by_label("Длительность раунда с этого этапа").fill("120")
    assert page.evaluate(MEASURE)["overflow"] == 0
    show_later_stage()
    sparring = {"kind": "sparring", "rounds": 1, "roundSeconds": 90,
                "later": {"from": "afterRounds", "count": 2, "rounds": 2, "roundSeconds": 120}}
    assert save() == {"3": sparring, "4": sparring}
    def select_all(kind):
        open_formats()
        dialog.get_by_label("Дисциплина").select_option(kind)
        dialog.get_by_role("button", name="Отметить все показанные").click()

    def show_summary(name):
        summary = dialog.locator(".bout-summary")
        summary.evaluate("el => el.scrollIntoView({block:'center', behavior:'instant'})")
        rect = summary.bounding_box()
        bar = dialog.locator(".bout-save").bounding_box()
        assert 0 < rect["y"] and rect["y"] + rect["height"] <= bar["y"] + 1
        assert page.evaluate(MEASURE)["overflow"] == 0
        page.set_viewport_size({"width": 1080, "height": 984})
        summary.evaluate("el => el.scrollIntoView({block:'end', behavior:'instant'})")
        page.screenshot(path=output / name)
        page.set_viewport_size({"width": 800, "height": 540})
        return summary.inner_text()

    stages = dialog.locator(".bout-stage")
    add_stage = dialog.get_by_role("button", name="Добавить этап")
    select_all("tul")
    add_stage.click()
    second = stages.nth(1)
    boundary = second.get_by_label("Когда менять формат")
    boundary.select_option("semi")
    assert dialog.locator(".bout-error").count() == 2
    assert dialog.get_by_role("button", name="Сохранить настройки").is_disabled()
    boundary.select_option("final")
    second.get_by_label("Тулей на встречу с этого этапа").select_option("1")
    show_later_stage()
    show_summary("stage-tul.png")
    multi_tul = {**tul, "later": [tul["later"], {"from": "lastRounds", "count": 1, "tuls": 1}]}
    assert save() == {"2": multi_tul, "6": multi_tul}

    select_all("sparring")
    assert stages.first.get_by_label("Когда менять формат").input_value() == "after"
    dialog.get_by_label("Длительность раунда, сек.", exact=True).fill("60")
    stages.first.get_by_label("Когда менять формат").select_option("quarter")
    stages.first.get_by_label("Длительность раунда с этого этапа").fill("60")
    add_stage.click()
    assert boundary.input_value() == "final"
    assert boundary.evaluate("el => document.activeElement === el")
    second.get_by_label("Длительность раунда с этого этапа").fill("120")
    show_later_stage()
    summary = show_summary("stage-sparring.png")
    assert summary.index("1 × 1:00") < summary.index("2 × 1:00") < summary.index("2 × 2:00")
    multi_sparring = {"kind": "sparring", "rounds": 1, "roundSeconds": 60, "later": [
        {"from": "lastRounds", "count": 3, "rounds": 2, "roundSeconds": 60},
        {"from": "lastRounds", "count": 1, "rounds": 2, "roundSeconds": 120},
    ]}
    assert save() == {"3": multi_sparring, "4": multi_sparring}

    select_all("sparring")
    assert stages.count() == 2
    assert second.get_by_label("Длительность раунда с этого этапа").input_value() == "120"
    second.get_by_role("button", name="Удалить этап 2").click()
    quarter_only = {**multi_sparring, "later": multi_sparring["later"][0]}
    assert save() == {"3": quarter_only, "4": quarter_only}
    select_all("tul")
    assert stages.count() == 2
    dialog.get_by_label("Другой формат на поздних этапах").uncheck()
    plain = {"kind": "tul", "tuls": 1}
    assert save() == {"2": plain, "6": plain}
    print("Stage settings: single, multiple, duplicate, reopen, removal and protected categories OK", flush=True)


def check_languages(page, url, output):
    for lang in ("ru", "en"):
        page.set_viewport_size({"width": 800, "height": 540})
        for scene in ("hardware", "manual"):
            page.goto(url + f"/?scene={scene}&lang={lang}")
            switch = page.locator(".op-device-switch")
            switch.wait_for()
            expected = {
                "ru": ("Без внешней панели", "Включить внешнюю панель"),
                "en": ("Without external scoring panel", "Use external scoring panel"),
            }[lang][0 if scene == "hardware" else 1]
            assert switch.inner_text().strip() == expected
            assert switch.evaluate("""el => {
                const b = el.getBoundingClientRect();
                const label = el.parentElement.querySelector('.op-device-label');
                return label.scrollWidth <= label.clientWidth + 1 &&
                    label.getBoundingClientRect().right <= b.left && b.right <= innerWidth && el.scrollWidth <= el.clientWidth + 1 &&
                    el.scrollHeight <= el.clientHeight + 1;
            }"""), (scene, lang)
            row = page.evaluate(MEASURE)
            assert row["timers"] == 4 and row["overflow"] == 0, (scene, lang, row)
            if lang == "en":
                page.screenshot(path=output / f"en-{scene}.png")
    page.set_viewport_size({"width": 1024, "height": 600})
    page.goto(url + "/?scene=secretary-journey&lang=en#/secretary")
    page.get_by_role("button", name="Load sample entries", exact=True).wait_for()
    assert page.evaluate(MEASURE)["overflow"] == 0
    page.screenshot(path=output / "en-draft.png")
    page.set_viewport_size({"width": 360, "height": 640})
    page.goto(url + "/judge.html?scene=phone-join")
    page.get_by_role("button", name="EN", exact=True).click()
    timekeeper = page.get_by_role("button", name="Mat referee Taken", exact=True)
    timekeeper.wait_for()
    assert timekeeper.is_disabled()
    page.get_by_label("4-digit PIN from the mat laptop").fill("4829")
    assert page.evaluate(MEASURE)["overflow"] == 0
    page.screenshot(path=output / "en-phone.png")
    print("Russian and English controls on the laptop and phone OK", flush=True)


def monitor_journey(page, url, output):
    page.set_viewport_size({"width": 1366, "height": 768})
    page.goto(url + "/?scene=secretary#/secretary")
    page.locator(".secretary-tabs").wait_for()
    data = ROOT / "apps/desktop/ui/src/fixtures"
    bouts = [json.loads((data / f"operator-{k}.json").read_text(encoding="utf-8"))["bout"]
             for k in ("running", "tul")]
    bouts[0]["number"] = 12
    first = bouts[0]["board"]
    first["red"]["name"], first["blue"]["name"] = "Соколов Д. А.", "Морозов И. В."
    first["header"]["category"], first["time"] = "Юниоры 14–15 лет, до 60 кг", "01:18"
    bouts[1]["board"]["header"]["category"] = "Юниорки 14–15 лет, туль"
    page.evaluate("""bouts => {
        const api = window.__TAURI_INTERNALS__;
        const original = api.invoke.bind(api);
        window.mode = 'live';
        window.exportsRequested = 0;
        api.invoke = async (cmd,...args) => {
            const collection = window.mode==='offline'
                ? {ready:[],pending:[2],failed:[],localError:false}
                : {ready:[2],pending:[],failed:[],localError:false};
            if(cmd === 'export_competition_logs') return collection;
            if(cmd === 'export_mat_monitor') {
                if(++window.exportsRequested === 1) throw 'disk';
                return true;
            }
            if(cmd !== 'host_mat_monitor') return original(cmd,...args);
            if(window.mode==='error') throw 'operator.assignment.hostOnly';
            const mats = bouts.map(({board,phase,number},i) => ({
                mat:i+1, local:i===0, online:i===0 || window.mode!=='offline',
                lastSeenMs:Date.now(), live:{...board,phase,number,division:i+10,onBoard:true,
                    category:board.header.category, device:'Hardware',link:'Connected',
                    resultsBehind:i, syncFailed:false}
            }));
            return {mats, collection, journalError:window.mode==='offline', events:[
                {kind:'verdict',mat:2,division:11,number:1,atMs:1000,screen:'tul',
                 redCells:mats[1].live.red.cells,blueCells:mats[1].live.blue.cells},
                {kind:'connected',mat:1,atMs:500}
            ]};
        };
    }""", bouts)
    page.get_by_role("button", name="Обзор ковров", exact=True).click()
    card = page.locator(".mat-card").filter(has_text="Ковёр 2")
    card.locator(".mat-judges summary").click()
    card.get_by_text("19.7", exact=True).first.wait_for()
    assert "1 · 0 · 4" in card.inner_text()
    assert "Вон-Хё" in card.inner_text()
    page.screenshot(path=output / "monitor.png")
    page.set_viewport_size({"width":1024, "height":600})
    assert page.evaluate(MEASURE)["overflow"] == 0
    assert card.locator("table").evaluate("t=>t.scrollWidth<=t.closest('article').clientWidth")
    page.set_viewport_size({"width":1366, "height":768})
    logs = page.locator(".mat-logs")
    logs.get_by_role("button", name="Собрать логи в ZIP").click()
    logs.get_by_text("ZIP сохранён.", exact=True).wait_for()
    history = page.locator(".mat-history")
    history.locator(":scope > summary").click()
    history.locator("select").select_option("2")
    assert history.locator("li").count() == 1
    history.locator("li summary").click()
    assert "19.7" in history.inner_text()
    history.locator("button").click()
    history.get_by_text("Не удалось сохранить журнал").wait_for()
    history.locator("button").click()
    history.get_by_text("Журнал сохранён").wait_for()
    page.evaluate("window.mode='offline'")
    card.get_by_text("Нет связи", exact=True).wait_for()
    logs.get_by_role("button", name="Собрать логи в ZIP").click()
    logs.get_by_text("Логи могут быть неполными", exact=False).wait_for()
    assert "Вон-Хё" not in card.inner_text()
    assert "Журнал отстаёт" in card.inner_text() and "Прогноз до" not in card.inner_text()
    assert "При последней связи" in card.inner_text()
    page.locator(".mat-monitor [role=alert]").first.wait_for()
    page.evaluate("window.mode='error'")
    page.locator(".mat-monitor").wait_for(state="detached")
    page.evaluate("window.mode='live'")
    card.get_by_text("Вон-Хё", exact=True).wait_for()
    print("Monitor: judges, journal, filter, failed write, retry, loss, refusal and recovery OK", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--port", type=int, default=4179)
    args = parser.parse_args()
    output = ROOT / "target" / ("screen-baseline" if args.baseline else "competition-e2e")
    output.mkdir(exist_ok=True, parents=True)
    env = os.environ.copy()
    if args.baseline:
        env["CHAMPTKD_TEST_DIST"] = str(output / "dist")
    server = subprocess.Popen(["node", "scripts/capture-guide-screenshots.mjs", "--serve", "--port", str(args.port)],
                              cwd=ROOT, env=env, stdout=subprocess.DEVNULL)
    try:
        url = f"http://127.0.0.1:{args.port}"
        for _ in range(100):
            if server.poll() is not None:
                raise RuntimeError("Could not start fixture server")
            try:
                with urlopen(url, timeout=1):
                    break
            except OSError:
                sleep(.1)
        with sync_playwright() as pw:
            browser = pw.chromium.launch(channel="msedge", headless=True)
            exercise(browser, url, output, args.baseline)
            browser.close()
    finally:
        server.terminate()
        server.wait(timeout=10)


if __name__ == "__main__":
    main()
