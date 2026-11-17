#!/usr/bin/env python3
"""A new design reaches the running Qt window at once: its palette and its page ground change without a restart.
Runs the window under its own Xvfb, so nothing opens on the real screen, sends the "design" message over the
window's socket and checks what the window now holds.

    tests/window_colours.py

Needs Xvfb and PyQt6. Exits 0 when the window holds the new design's colours. A window that does not know the
message keeps the colours it started with and exits 1.
"""
import importlib.util
import os
import shutil
import subprocess
import sys
import tempfile
import time

WINDOW = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "desktop", "window.py")
START = ["rust", "#101820", "#f0e0d0", "#ff8800"]
PICKED = ["shell", "#1b2d1f", "#e8f5e9", "#44cc66"]


def probe():
    """Runs inside the window's process: the window is the real window.py, only its application class is wrapped
    so that a timer can send the pick once the event loop runs and read the result afterwards."""
    from PyQt6.QtCore import QTimer
    from PyQt6.QtGui import QPalette
    from PyQt6.QtNetwork import QLocalSocket
    from PyQt6.QtWebEngineWidgets import QWebEngineView
    from PyQt6.QtWidgets import QApplication

    spec = importlib.util.spec_from_file_location("window", WINDOW)
    window = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(window)

    class Probe(QApplication):
        def __init__(self, args):
            super().__init__(args)
            QTimer.singleShot(800, self.pick)

        def pick(self):
            sock = QLocalSocket()
            sock.connectToServer(window.SOCKET)
            sock.waitForConnected(1000)
            sock.write(("design " + " ".join(PICKED)).encode())
            sock.flush()
            sock.waitForBytesWritten(1000)
            QTimer.singleShot(1000, self.report)

        def report(self):
            pal = self.palette()
            view = next(w for w in self.topLevelWidgets() if isinstance(w, QWebEngineView))
            got = [pal.color(QPalette.ColorRole.Window).name(), pal.color(QPalette.ColorRole.WindowText).name(),
                   view.page().backgroundColor().name()]
            want = [PICKED[1], PICKED[2], PICKED[1]]
            print("want %s got %s" % (want, got))
            self.exit(0 if got == want else 1)

    window.QApplication = Probe
    sys.argv = [WINDOW, "http://127.0.0.1:9/"] + START
    sys.exit(window.main())


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "--probe":
        return probe()
    need = [t for t in ("Xvfb",) if not shutil.which(t)]
    if need:
        sys.exit("missing: " + ", ".join(need))
    d = tempfile.mkdtemp(prefix="hiai-colours-")
    os.chmod(d, 0o700)
    disp = ":%d" % (90 + os.getpid() % 9)
    env = dict(os.environ, DISPLAY=disp, XDG_RUNTIME_DIR=d, TMPDIR=d, XDG_CONFIG_HOME=d, XDG_DATA_HOME=d,
               HOME=d, QT_QPA_PLATFORM="xcb")
    xvfb = subprocess.Popen(["Xvfb", disp, "-screen", "0", "1600x1000x24", "-nolisten", "tcp"],
                            stderr=subprocess.DEVNULL, start_new_session=True)
    try:
        time.sleep(1.5)
        app = subprocess.run([sys.executable, os.path.abspath(__file__), "--probe"], env=env, timeout=60,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        sys.stdout.write(app.stdout)
        if app.returncode:
            sys.stderr.write(app.stderr)
        sys.exit(app.returncode)
    finally:
        try:
            os.killpg(xvfb.pid, 9)
        except ProcessLookupError:
            pass
        shutil.rmtree(d, ignore_errors=True)


if __name__ == "__main__":
    main()
