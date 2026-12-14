"""Rehearse a mat using real mobile clients, PhoneServer, MatSession and the hall UI.

Builds the required components, then uses only loopback and disposable synthetic
tournaments. See docs/qa-hardware-rehearsal.md.
"""
import argparse
import asyncio
from contextlib import asynccontextmanager
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from playwright.async_api import async_playwright, expect

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "target/qa-sim"
DIST = ROOT / "apps/desktop/ui/dist"
BINARY = ROOT / "target/debug/examples" / ("simulated_mat.exe" if os.name == "nt" else "simulated_mat")
RED, BLUE = "КРАСНЫЙ", "СИНИЙ"
VIEWPORTS = [(360, 640), (375, 667), (390, 844), (412, 915), (360, 740)]


def check(ok, reason):
    if not ok:
        raise AssertionError(reason)


class Mat:
    async def read(self):
        line = await asyncio.wait_for(self.process.stdout.readline(), 15)
        check(line, "Mat process stopped before answering")
        return json.loads(line)

    async def send(self, cmd, *, refused=False, **kw):
        self.process.stdin.write(json.dumps(dict(cmd=cmd, **kw)).encode() + b"\n")
        await self.process.stdin.drain()
        reply = await self.read()
        check(("error" in reply) == refused, f"{cmd} unexpected response: {reply.get('error', 'accepted')}")
        return reply


@asynccontextmanager
async def mat_session():
    with tempfile.TemporaryDirectory(dir=OUT) as directory:
        mat = Mat()
        # Do not lock Cargo's output executable during Windows builds.
        binary = shutil.copy2(BINARY, directory)
        mat.process = await asyncio.create_subprocess_exec(
            binary, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
            env=dict(os.environ, TEMP=directory, TMP=directory, TMPDIR=directory),
        )
        try:
            hello = await mat.read()
            mat.base = f"http://127.0.0.1:{hello['port']}"
            mat.pin = hello["pin"]
            yield mat
        finally:
            mat.process.stdin.close()
            try:
                await asyncio.wait_for(mat.process.wait(), 8)
            except asyncio.TimeoutError:
                mat.process.kill()
                await mat.process.wait()
                raise
            check(mat.process.returncode == 0, "Mat process failed")


# Only the WebView host is replaced. Both the initial query and mat-board events
# carry the exact snapshot read from Rust. We never synthesize any displayed text.
HOST = """
let seq = 0, current, callbacks = new Map(), events = new Map();
window.__TAURI_EVENT_PLUGIN_INTERNALS__ = {unregisterListener: (_, id) => events.delete(id)};
window.__TAURI_INTERNALS__ = {
  metadata: {currentWindow:{label:"board"},currentWebview:{label:"board"}},
  transformCallback(cb) { callbacks.set(++seq, cb); return seq; },
  unregisterCallback(id) { callbacks.delete(id); },
  async invoke(cmd, args) {
    switch (cmd) {
      case "get_board_settings": return {language: "ru", animations: true};
      case "get_board_view": return current;
      case "plugin:event|listen": events.set(args.handler, args.event); return args.handler;
      case "plugin:event|unlisten": events.delete(args.eventId); return;
      default: throw new Error("Unexpected board command: " + cmd);
    }
  }
};
window.receiveBoard = ([snapshot, silent]) => {
  current = snapshot;
  let received = 0;
  if (!silent) for (const [id, event] of events) if (event === 'mat-board') {
    callbacks.get(id)({event, id, payload: current});
    received++;
  }
  return received;
};
"""


async def open_hall(browser, mat, board, errors):
    page = await browser.new_page(viewport={"width": 1366, "height": 768})
    page.on("pageerror", lambda e: errors.append(str(e)))
    await page.route(mat.base + "/index.html", lambda route: route.fulfill(path=DIST / "index.html"))
    await page.add_init_script(HOST + "\nwindow.receiveBoard([" + json.dumps(board) + ", true]);")
    await page.goto(mat.base + "/index.html#/board")
    await page.locator("[data-route=board] .board-cell, [data-route=board] [data-cell]").first.wait_for(timeout=9000)
    return page


async def load_phone(browser, mat, number, errors):
    width, height = VIEWPORTS[number - 1]
    page = await browser.new_page(
        viewport={"width": width, "height": height}, is_mobile=True, has_touch=True, locale="ru-RU",
    )
    page.set_default_timeout(10000)
    page.on("pageerror", lambda e: errors.append(f"phone {number}: {e}"))
    failed = []

    def asset_failure(request, reason):
        if request.resource_type in ("document", "script", "stylesheet"):
            failed.append(f"{request.url.split('?')[0]}: {reason}")

    page.on("requestfailed", lambda req: asset_failure(req, req.failure))
    page.on("response", lambda res: asset_failure(res.request, res.status) if res.status >= 400 else None)
    try:
        await page.goto(mat.base + "/judge.html")
        await page.locator(".jg-role-btn").nth(number - 1).wait_for()
    except Exception as exc:
        raise AssertionError(f"Phone {number} did not load. Assets: {failed}. Page errors: {errors}") from exc
    check(not failed, f"Phone {number} failed to load assets: {failed}")
    return page


async def join_phone(page, mat, number):
    await page.locator(".jg-role-btn").nth(number - 1).tap()
    await page.locator(".jg-pin-input").fill(mat.pin)
    async with page.expect_response(mat.base + "/api/join") as joined:
        await page.locator(".jg-primary-btn").tap()
    response = await joined.value
    check(response.ok, f"seat {number} join HTTP {response.status}")
    await page.locator(".jg-role-badge").wait_for()
    return page


async def open_phones(browser, mat, seats, errors):
    # All browser contexts share 127.0.0.1. Cold-loading five sets of JS/CSS
    # together can exceed the server's 16 connections per IP. Load the pages
    # first, then join concurrently and keep all judges live for the bout.
    phones = {i: await load_phone(browser, mat, i, errors) for i in seats}
    await asyncio.gather(*(join_phone(page, mat, i) for i, page in phones.items()))
    return phones


def pad(phone, name, side):
    return phone.get_by_role("button", name=f"{name} · {side}", exact=True)


async def tap(phone, name, side):
    async with phone.expect_response(lambda r: r.url.endswith("/api/press") and r.status < 500) as result:
        await pad(phone, name, side).tap()
    response = await result.value
    check(response.ok, f"{name} {side} rejected, HTTP {response.status}")
    return response.request.post_data_json


async def lost_ack(phone, name, side):
    """First tap really enters PhoneServer. Discard its reply after acceptance."""
    sent, accepted = [], []

    async def intercept(route):
        sent.append(route.request.post_data_json)
        if len(sent) == 1:
            accepted.append((await route.fetch(max_retries=0)).status)
            await route.abort("failed")
        else:
            await route.continue_()

    await phone.route("**/api/press", intercept)
    try:
        retry = await tap(phone, name, side)
        check(accepted == [200] and sent == [retry, retry], "retry changed the press or lost the original")
    finally:
        await phone.unroute("**/api/press", intercept)
    return retry


async def delayed_tap(phone, name, side, change_phase):
    """Hold a real DOM tap off the wire until the next scoring period."""
    arrived, release = asyncio.Event(), asyncio.Event()

    async def hold(route):
        arrived.set()
        await release.wait()
        await route.continue_()

    await phone.route("**/api/press", hold)
    try:
        async with phone.expect_response("**/api/press") as response:
            await pad(phone, name, side).tap()
            await asyncio.wait_for(arrived.wait(), 3)
            new_state = await change_phase()
            release.set()
        reply = await response.value
        check(reply.status == 409 and (await reply.json())["error"] == "stale_attempt",
              f"Delayed tap reached next period, HTTP {reply.status}")
        return new_state
    finally:
        release.set()
        await phone.unroute("**/api/press", hold)


async def refused_tap(mat, page, valid, state, reason="mat_refused"):
    """A phone may be showing an older screen, so also try the current ID while locked."""
    data = dict(valid, seq=100000 + state["attempt"], attempt=state["attempt"])
    response = await page.request.post(mat.base + "/api/press", data=data)
    check(response.status == 409 and (await response.json())["error"] == reason,
          f"Expected {reason}, HTTP {response.status}")
    after = await mat.send("view")
    for key in ["red", "blue", "board", "played", "outbox"]:
        check(state[key] == after[key], f"Rejected input changed {key}")


def counts(red, blue):
    margins = [r - b for r, b in zip(red, blue)]
    return [sum(d > 0 for d in margins), margins.count(0), sum(d < 0 for d in margins)]


async def verify(hall, phones, state, red, blue, label, *, silent=False, picture=False):
    """Compare independently expected judge points, individual screens and actual DOM totals."""
    board = state["board"]
    tul = board["screen"] == "tul"
    def digits(value):
        return f"{value / 10:.1f}" if tul else str(value)

    votes = counts(red, blue)
    for side, expected in (("red", red), ("blue", blue)):
        check(board[side]["cells"][:len(expected)] == expected,
              f"{label} {side} backend: {board[side]['cells']} expected {expected}")
    if board.get("votes"):
        actual = [board["votes"][key] for key in ("red", "draw", "blue")]
        check(actual == votes, f"{label} backend votes: {actual} expected {votes}")
    delivered = await hall.evaluate("args => window.receiveBoard(args)", [board, silent])
    check(delivered == int(not silent), f"{label} unexpected number of board observers: {delivered}")
    checks = []
    for side, expected in (("red", red), ("blue", blue)):
        cells = hall.locator(f".sb-{side} [data-cell]" if tul else f".board-cells.board-{side.title()} .board-cell")
        checks.append(expect(cells).to_have_text([digits(value) for value in expected]))
        for i, phone in phones.items():
            checks.append(expect(phone.locator(f".jg-side-{side} .jg-score-box")).to_have_text(digits(expected[i - 1])))
    selectors = (["[data-vote=red]", "[data-vote=draw]", "[data-vote=blue]"] if tul else
                 [".board-total.board-Red", ".board-total-middle", ".board-total.board-Blue"])
    for selector, value in zip(selectors, votes):
        checks.append(expect(hall.locator(selector)).to_have_text(str(value)))
        checks.append(expect(hall.locator(selector)).to_be_visible())
    await asyncio.gather(*checks)
    if picture:
        await hall.screenshot(path=OUT / (label + ".png"))
    record = dict(step=label, red=red, blue=blue, votes=votes, linked=state["linked"], attempt=state["attempt"])
    print(json.dumps(record), flush=True)
    return record

async def scenario(browser, name, mat):
    tul = name == "tul"
    seats = [1, 2, 3, 4, 5] if tul else [1, 3]
    errors, log = [], []
    phones = await open_phones(browser, mat, seats, errors)
    duplicate = await phones[1].request.post(mat.base + "/api/join", data={
        "pin": mat.pin, "role": {"kind": "judge", "judge": 1}
    })
    check(duplicate.status == 409 and (await duplicate.json())["error"] == "seat_occupied",
          "A second client was able to take an occupied seat")
    state = await mat.send("start", kind="tul" if tul else "sparring")
    check([i for i, src in enumerate(state["hybridJudges"], 1) if src == "Phone"] == seats, "seat assignment")
    hall = await open_hall(browser, mat, state["board"], errors)
    red = [100] * 5 if tul else [0] * 4
    blue = list(red)

    async def verify_step(label, state=None, **options):
        record = await verify(hall, phones, state or await mat.send("view"), red[:], blue[:], label, **options)
        log.append(record)

    await verify_step(name + "-start", state)
    for i, page in phones.items():
        check(await page.locator(".jg-pad button, .jg-undo-row button").evaluate_all("""buttons =>
          buttons.length >= 6 && buttons.every(b => {
            const r = b.getBoundingClientRect();
            return r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth
              && b.scrollWidth <= b.clientWidth;
          })"""), f"Clipped controls on phone {i}")
        if tul:
            for side in RED, BLUE:
                await expect(pad(page, "−0,5", side)).to_be_disabled()
    if tul:
        first = await lost_ack(phones[1], "−0,2", RED)
        red[0] -= 2
        await verify_step("tul-ack-lost", picture=True)
        await asyncio.gather(*(tap(p, "−0,2", BLUE if i < 4 else RED) for i, p in phones.items()))
        red = [98, 100, 100, 98, 98]
        blue = [98, 98, 98, 100, 100]
        await verify_step("tul-five-together", picture=True)
        await phones[5].reload()
        await expect(pad(phones[5], "−0,2", RED)).to_be_enabled()
        await tap(phones[5], "Отменить −0,2", RED)
        red[4] = 100
        await verify_step("tul-reload")
        # Drop just the fifth browser's network. Keep the mat and the four other
        # clients online. A new snapshot is required before unlocking the keys.
        await phones[5].context.set_offline(True)
        try:
            await expect(phones[5].locator(".jg-dot-off")).to_be_visible(timeout=12000)
            await expect(pad(phones[5], "−0,2", RED)).to_be_disabled()
            await tap(phones[2], "Обнулить", RED)
            red[1] = 0
        finally:
            await phones[5].context.set_offline(False)
        await expect(pad(phones[5], "−0,2", RED)).to_be_enabled(timeout=16000)
        await verify_step("tul-reconnected")
        await tap(phones[5], "−0,2", BLUE)
        blue[4] = 98
        await verify_step("tul-fifth-resumed")
        await tap(phones[5], "Отменить −0,2", BLUE)
        blue[4] = 100
        await verify_step("tul-zero")
        await tap(phones[2], "Отменить обнуление", RED)
        red[1] = 100
        await verify_step("tul-undo-zero")
        await tap(phones[1], "Отменить −0,2", RED)
        red[0] = 100
        await verify_step("tul-red-leads", picture=True)

        async def change_pass():
            saved = await mat.send("save")
            check(saved["capture"]["captured"] == 1, "First pass was not recorded")
            await mat.send("confirm", refused=True)
            await refused_tap(mat, phones[1], first, saved)
            return await mat.send("next")

        await delayed_tap(phones[4], "−0,2", RED, change_pass)
        red, blue = [100] * 5, [100] * 5
        await verify_step("tul-second-live")
        await asyncio.gather(*(tap(p, "−0,2", RED) for p in phones.values()))
        red = [98] * 5
        for _ in range(29):
            await tap(phones[3], "−0,2", RED)
        red[2] = 40
        await verify_step("tul-4-0", picture=True)
        await tap(phones[3], "−0,2", RED)
        red[2] = 38
        await verify_step("tul-3-8", picture=True)
        await phones[3].screenshot(path=OUT / "tul-phone-3-8.png")
        finished = await mat.send("save")
        check(finished["capture"]["captured"] == 2, "Second pass not recorded")
        red, blue = [198, 198, 138, 196, 198], [198, 198, 198, 200, 200]
        await verify_step("tul-sum", finished, picture=True)
        await expect(pad(phones[1], "−0,2", RED)).to_be_disabled()
        await phones[1].screenshot(path=OUT / "tul-phone-closed.png")
        winner = "Blue"
    else:
        first = await lost_ack(phones[1], "+2", RED)
        red[0] = 2
        await verify_step("sparring-ack-lost")
        await tap(phones[3], "+1", BLUE)
        blue[2] = 1
        raw = dict(red=[9, 2, 7, 1, 0], blue=[8, 0, 3, 0, 0])
        red = [2, 2, 0, 1]
        await verify_step("sparring-hybrid", await mat.send("frame", **raw), picture=True)
        await verify_step("sparring-repeat-panel", await mat.send("frame", **raw))
        offline = await mat.send("drop")
        await verify_step("sparring-usb-lost", offline)
        await expect(pad(phones[1], "+1", RED)).to_be_disabled()
        await refused_tap(mat, phones[1], first, offline)
        await mat.send("frame", refused=True, **raw)
        restored = await mat.send("reconnect")
        await verify_step("sparring-restored", restored)
        for stale_attempt in (first["attempt"], offline["attempt"]):
            check(stale_attempt != restored["attempt"], "Old phone input survived USB loss")
            await refused_tap(mat, phones[1], first, dict(restored, attempt=stale_attempt), "stale_attempt")
        await expect(pad(phones[1], "+1", RED)).to_be_enabled()
        await tap(phones[3], "+2", RED)
        red[2] = 2
        await verify_step("sparring-resync", silent=True, picture=True)

        # A power cycle is a different failure from a USB reconnect. The
        # physical counters start at zero but the saved cards must survive.
        reset = await mat.send("powercycle")
        check(reset["judgeLocked"] and reset["panelResume"], "Missing restart confirmation")
        await verify_step("sparring-power-cycle", reset)
        await mat.send("resumepanel", attempt=first["attempt"], refused=True)
        recovered = await mat.send("resumepanel", attempt=reset["panelResume"]["attempt"])
        check(recovered["panelCarryActive"], "No score carry after reset")
        await verify_step("sparring-panel-resumed", recovered)
        await mat.send("resumepanel", attempt=reset["panelResume"]["attempt"], refused=True)
        await mat.send("resume")
        after = dict(red=[0, 1, 0, 0, 0], blue=[0, 0, 0, 1, 0])
        red[1] += 1
        blue[3] += 1
        await verify_step("sparring-panel-new-points", await mat.send("frame", **after))
        await verify_step("sparring-panel-repeat", await mat.send("frame", **after), picture=True)
        await tap(phones[1], "+1", RED)
        red[0] += 1
        await verify_step("sparring-panel-and-phone", picture=True)

        async def restart_timer():
            paused = await mat.send("pause")
            check(paused["phase"] == "paused", "Expected pause")
            await refused_tap(mat, phones[1], first, paused)
            return await mat.send("resume")

        await delayed_tap(phones[1], "+1", RED, restart_timer)
        await verify_step("sparring-resume")
        rest = await mat.send("finish")
        check(rest["phase"] == "break", "No break between rounds")
        await expect(pad(phones[1], "+1", RED)).to_be_disabled()
        await refused_tap(mat, phones[1], first, rest)
        await mat.send("confirm", refused=True)
        await verify_step("sparring-next-round", await mat.send("next"))
        await tap(phones[1], "+1", BLUE)
        blue[0] = 1
        finished = await mat.send("finish")
        await verify_step("sparring-ended", finished, picture=True)
        await expect(pad(phones[1], "+1", RED)).to_be_disabled()
        winner = "Red"

    check(finished["action"].get("winner") == winner, "Unexpected decision before confirmation")
    await refused_tap(mat, phones[1], first, finished)
    confirmed = await mat.send("confirm")
    check(confirmed["decision"] == winner and confirmed["played"] == 1, "Unexpected result in bracket")
    check(confirmed["outbox"] == (2 if tul else 1), "Incorrect number of results in outbox")
    await mat.send("confirm", refused=True)
    next_bout = await mat.send("start", kind=name)
    check(next_bout["attempt"] != first["attempt"], "Reused attempt")
    stale = dict(next_bout, attempt=first["attempt"])
    await refused_tap(mat, phones[1], first, stale, "stale_attempt")
    check(next_bout["played"] == 1 and next_bout["outbox"] == confirmed["outbox"], "Duplicate result")
    log.append(dict(step="confirmed", winner=winner, played=1, outbox=confirmed["outbox"]))
    print(json.dumps(log[-1]), flush=True)
    if not tul:
        # The panel has no points of its own. Both its ready frame after a break
        # and its 0:00 frame at the final signal can look like a cleared bout.
        phones.update(await open_phones(browser, mat, [2, 4], errors))
        red, blue = [0] * 4, [0] * 4
        await verify_step("four-phones-new-bout")
        await asyncio.gather(*(tap(p, "+1", RED) for p in phones.values()))
        red = [1] * 4
        rest = await mat.send("finish")
        check(rest["phase"] == "break", "No regular break")
        await asyncio.gather(*(p.set_viewport_size(dict(width=640, height=360)) for p in phones.values()))
        await verify_step("four-phones-rotated", await mat.send("next"))
        await asyncio.gather(*(tap(p, "+1", RED) for p in phones.values()))
        red = [2] * 4
        await verify_step("four-phones-final", await mat.send("finish"))
        final = await mat.send("confirm")
        await mat.send("confirm", refused=True)
        check(final["decision"] == "Red" and final["played"] == 2 and final["outbox"] == 2,
              "The phone-only result was lost or duplicated")
    check(not errors, errors)
    return log


async def rotation(browser, mat, kind):
    errors, requests = [], []
    phone = (await open_phones(browser, mat, [1], errors))[1]
    phone.on("request", lambda r: requests.append(r.url.split("?")[0].split("/")[-1]))
    start = await mat.send("start", kind=kind)
    check(start["board"]["screen"] == ("teamSparring" if kind == "team" else kind), "Wrong discipline")
    tul = kind == "tul"
    red, blue = ("−0,2", "−0,2") if tul else ("+1", "+2")
    first = await tap(phone, red, RED)
    scores = phone.locator(".jg-score-box")
    sizes = [(640, 360), (844, 390), (640, 280), (568, 320)]
    for width, height in sizes:
        await phone.set_viewport_size(dict(width=width, height=height))
        await expect(phone.locator(".jg-delivery [role=status]")).to_have_text("На связи")
        await expect(scores).to_have_text(["9.8", "10.0"] if tul else ["1", "0"])
        clipped = await phone.evaluate("""() => {
          const nodes = document.querySelectorAll('.jg-pad button,.jg-undo-row button,.jg-score-box,.jg-clock');
          return [...nodes].filter(el => {
            if (!el.textContent.trim()) return false;
            const r = el.getBoundingClientRect();
            return r.top < 0 || r.left < 0 || r.bottom > innerHeight + .5 || r.right > innerWidth + .5 ||
              el.scrollWidth > el.clientWidth + 1 || el.scrollHeight > el.clientHeight + 1 ||
              !el.contains(document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2));
          }).map(el => el.innerText);
        }""")
        if clipped or width == 568:
            await phone.screenshot(path=OUT / f"rotation-{kind}-{width}x{height}.png")
        check(not clipped, f"{kind} {width}x{height}: clipped or covered controls: {clipped}")

    second = await tap(phone, blue, BLUE)
    await expect(scores.nth(1)).to_have_text("9.8" if tul else "2")
    await phone.set_viewport_size(dict(width=360, height=640))
    third = await tap(phone, red, RED)
    await expect(scores).to_have_text(["9.6", "9.8"] if tul else ["2", "2"])
    state = await mat.send("view")
    points = [state["red"][0], state["blue"][0]]
    check(points == ([96, 98] if tul else [2, 2]), f"{kind}: incorrect points after rotation")
    taps = (first, second, third)
    check(len({t["token"] for t in taps}) == 1 and len(state["seats"]) == 1, "Phone seat changed")
    check(all(t["attempt"] == start["attempt"] for t in taps), "Attempt changed during rotation")
    check([t["seq"] for t in taps] == [1, 2, 3], "Press sequence interrupted")
    check("join" not in requests and requests.count("press") == 3, "Unexpected join or press")
    if kind == "sparring":
        check((await mat.send("finish"))["phase"] == "break", "No regular break")
        next_round = await mat.send("next")
        check([next_round["red"][0], next_round["blue"][0]] == points,
              "Phone-only scores lost during the break")
        await expect(scores).to_have_text(["2", "2"])
    check(not errors, errors)
    return dict(kind=kind, landscape=sizes, presses=3, points=points)


def prepare():
    env = dict(os.environ, TEMP=str(OUT), TMP=str(OUT), TMPDIR=str(OUT))
    env.setdefault("CARGO_PROFILE_DEV_DEBUG", "0")
    env.setdefault("CARGO_PROFILE_TEST_DEBUG", "0")
    npm = "npm.cmd" if os.name == "nt" else "npm"
    commands = [
        [npm, "--prefix", "apps/desktop/ui", "run", "build"],
        ["cargo", "test", "--locked", "-p", "champ-mat", "--test", "panel_rehearsal", "-j", "3"],
        ["cargo", "build", "--locked", "-p", "champ-phone", "--example", "simulated_mat", "-j", "3"],
    ]
    for cmd in commands:
        subprocess.run(cmd, check=True, cwd=ROOT, env=env)


async def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--channel", default="msedge")
    parser.add_argument("--skip-build", action="store_true", help="Run just the browser cases with existing binaries")
    parser.add_argument("--case", choices=["all", "tul", "sparring", "rotation"], default="all")
    args = parser.parse_args()
    OUT.mkdir(exist_ok=True, parents=True)
    if not args.skip_build:
        prepare()
    check(BINARY.exists() and (DIST / "index.html").exists(), "Build simulated_mat and the UI first")
    cases = ["tul", "sparring", "rotation"] if args.case == "all" else [args.case]
    async with async_playwright() as pw:
        browser = await pw.chromium.launch(channel=args.channel, headless=True)
        try:
            for name in cases:
                log = []
                for kind in (("tul", "sparring", "team") if name == "rotation" else (name,)):
                    async with mat_session() as mat:
                        try:
                            if name == "rotation":
                                log.append(await rotation(browser, mat, kind))
                                print(json.dumps(log[-1]), flush=True)
                            else:
                                log = await scenario(browser, kind, mat)
                        finally:
                            await asyncio.gather(*(ctx.close() for ctx in browser.contexts))
                (OUT / f"{name}.json").write_text(json.dumps(log, indent=2), encoding="utf-8")
                print(f"{name} OK", flush=True)
        finally:
            await browser.close()
    print(f"ChampTKD OK - {OUT}", flush=True)


if __name__ == "__main__":
    asyncio.run(main())
