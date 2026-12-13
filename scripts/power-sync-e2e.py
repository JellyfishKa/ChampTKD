"""Test the desktop HTTP publisher against an isolated, in-memory receipt service."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import subprocess
import sys
import threading

ROOT = Path(__file__).resolve().parents[1]
seen = []


class Receipt(BaseHTTPRequestHandler):
    def do_PUT(self):
        assert self.path.startswith("/api/live-power/champ-test/")
        assert self.headers["Authorization"] == "Bearer local-test-token"
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert len(body["athletes"]) == len({row["id"] for row in body["athletes"]}) == 2
        status = "updated"
        if seen:
            assert self.path == seen[0][0]
            prev = seen[-1][1]
            if body == prev:
                status = "unchanged"
            else:
                assert body["revision"] > prev["revision"]
        seen.append((self.path, body, status))
        reply = json.dumps({"revision": body["revision"], "status": status}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(reply)))
        self.end_headers()
        self.wfile.write(reply)


def main():
    cmd = ([sys.argv[1]] if len(sys.argv) > 1 else [
        "cargo", "test", "--locked", "-p", "champtkd-desktop", "--lib", "--"
    ])
    cmd += ["--ignored", "sends_power_trial_to_local_vk_server"]
    with ThreadingHTTPServer(("127.0.0.1", 0), Receipt) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            subprocess.run(cmd, check=True, cwd=ROOT, timeout=300, env={
                **os.environ, "NO_PROXY": "127.0.0.1",
                "CHAMPTKD_VK_TEST_PORT": str(server.server_port),
            })
        finally:
            server.shutdown()
            thread.join()
    assert [s for _, _, s in seen] == ["updated"] * 4 + ["unchanged"]
    first, tie, extra, closed, restart = [body for _, body, _ in seen]
    assert [s["completed"] for s in (first, tie, extra, closed, restart)] == [False]*3 + [True]*2
    assert first["athletes"][1]["total"] is None
    assert [row["place"] for row in tie["athletes"]] == [1, 1]
    assert extra["athletes"][0]["id"] != first["athletes"][0]["id"]
    assert extra["athletes"][0]["attempts"][1]["points"] == 11
    assert closed == restart
    print("Power: first score, tie, extra attempt, finish and idempotent restart OK")


if __name__ == "__main__":
    main()
