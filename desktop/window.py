#!/usr/bin/env python3
# X-hi-ai=1 (written by `hi-ai desktop install`; `hi-ai desktop remove` takes it away)
"""The hi.ai app window: a Qt web view with its own name, so the taskbar shows the {ai} icon of
hi-ai-window.desktop and never another app's (Chromium app windows are named after their host, and a
launcher that claims 127.0.0.1 took every local app window). Minimise and close hide it; the {ai} tray
icon of the server, or `hi-ai open`, shows it again. Close asks, then quits hi.ai. One copy runs, and it ends
when the server stops.

    python3 window.py <url> [<design> <ground> <ink> <signal>]

The server passes the picked design and its three colours. A new pick changes the window icon, the title bar colours
and the page ground at once.
"""
import http.cookiejar
import json
import os
import socket
import sys
import time
import urllib.request
from urllib.parse import urlsplit

from PyQt6.QtCore import QSettings, Qt, QTimer, QUrl
from PyQt6.QtGui import QColor, QDesktopServices, QIcon, QPalette
from PyQt6.QtNetwork import QLocalServer, QLocalSocket
from PyQt6.QtWebEngineCore import QWebEnginePage, QWebEngineProfile
from PyQt6.QtWebEngineWidgets import QWebEngineView
from PyQt6.QtWidgets import QApplication, QMessageBox

SOCKET = "hi-ai-window-%d" % os.getuid()


class Page(QWebEnginePage):
    """hi.ai's own pages stay in the window; every other address opens in the person's default browser
    (13 Nov 2026: the seat asks the site in the browser where the person is signed in)."""

    def __init__(self, profile, parent, home):
        super().__init__(profile, parent)
        self.home = home

    def acceptNavigationRequest(self, url, kind, main):
        if url.toString().startswith(self.home) or url.scheme() in ("data", "blob", "about"):
            return True
        QDesktopServices.openUrl(url)
        return False

    def createWindow(self, kind):
        # target=_blank or window.open: a throwaway page whose first address goes to the browser
        page = Page(self.profile(), self.parent(), self.home)
        page.urlChanged.connect(lambda u: (QDesktopServices.openUrl(u), page.deleteLater()))
        return page


class Window(QWebEngineView):
    def __init__(self, profile, url, ground=None):
        super().__init__()
        u = QUrl(url)
        self.setPage(Page(profile, self, "%s://%s:%d/" % (u.scheme(), u.host(), u.port(80))))
        # the design's ground behind every page change, so no other colour flashes
        if ground:
            self.page().setBackgroundColor(QColor(ground))
        self.setWindowTitle("hi.ai")
        self.url = url
        self.quitting = False
        self.shown_at = 0.0
        g = QSettings("hi-ai", "window").value("geometry")
        if g is None or not self.restoreGeometry(g):
            self.resize(1280, 860)
        self.load(QUrl(url))

    def keep(self):
        QSettings("hi-ai", "window").setValue("geometry", self.saveGeometry())

    def changeEvent(self, e):
        # minimise means: into the tray. Decide a moment later, and only if it is still minimised: while the window
        # comes back, KWin can report "minimised" for a few milliseconds, and hiding then lost the window (13 Nov 2026)
        if e.type() == e.Type.WindowStateChange and self.isMinimized() and time.monotonic() - self.shown_at > 1:
            QTimer.singleShot(200, lambda: self.isMinimized() and self.away())
        super().changeEvent(e)

    def closeEvent(self, e):
        self.keep()
        if self.quitting:
            return e.accept()
        e.ignore()
        if self.ask_quit():
            self.quitting = True
            quit_server(self.url)
            QApplication.quit()

    def ask_quit(self):
        busy = running(self.url)
        box = QMessageBox(self)
        box.setWindowTitle("Quit hi.ai")
        box.setText("Quit hi.ai?")
        box.setInformativeText(
            ("%d task%s on the board %s still running and will stop. Their work so far stays in their worktrees."
             % (busy, "" if busy == 1 else "s", "is" if busy == 1 else "are")) if busy else
            "Your board, notes and reports are saved. To keep hi.ai running in the tray, minimise the window instead.")
        yes = box.addButton("Quit", QMessageBox.ButtonRole.AcceptRole)
        box.addButton("Cancel", QMessageBox.ButtonRole.RejectRole)
        box.setDefaultButton(yes)
        box.exec()
        return box.clickedButton() is yes

    def away(self):
        self.keep()
        # only hide. Clearing "minimised" on a hidden window makes Qt on X11 map it again behind its own back:
        # a dead copy stays on screen and takes no clicks (found 13 Nov 2026, tests/window_minimise.py)
        self.hide()

    def bring(self):
        self.shown_at = time.monotonic()
        # leave "minimised" first, then show: one normal map, and a maximised window comes back maximised
        self.setWindowState(self.windowState() & ~Qt.WindowState.WindowMinimized)
        self.show()
        self.raise_()
        self.activateWindow()


def colours(app, design):
    """The design's colours for hi.ai's own windows: KDE draws the title bar and its buttons from
    hi-ai-<design>.colors next to this file (the desktop's scheme stays as it is), and the quit question uses the
    same ground and ink. Started without a design, the window keeps the system's colours."""
    if not design:
        return
    name, ground, ink = design[0], QColor(design[1]), QColor(design[2])
    scheme = os.path.join(os.path.dirname(os.path.abspath(__file__)), "hi-ai-%s.colors" % name)
    if os.path.exists(scheme):
        app.setProperty("KDE_COLOR_SCHEME_PATH", scheme)
    pal = QPalette()
    R = QPalette.ColorRole
    for role, col in [(R.Window, ground), (R.WindowText, ink), (R.Base, ground), (R.AlternateBase, ground),
                      (R.Text, ink), (R.Button, ground), (R.ButtonText, ink), (R.Highlight, ink),
                      (R.HighlightedText, ground), (R.ToolTipBase, ground), (R.ToolTipText, ink),
                      (R.PlaceholderText, ink), (R.Link, ink)]:
        pal.setColor(role, col)
    app.setPalette(pal)


def call(url, path, method="GET"):
    u = urlsplit(url)
    origin = "%s://%s" % (u.scheme, u.netloc)
    # a change needs the cookie a hi.ai page gets with its HTML, so fetch the page first
    opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()))
    if method != "GET":
        opener.open(origin + "/", timeout=3).close()
    req = urllib.request.Request(origin + path, method=method, data=b"{}" if method == "POST" else None,
                                 headers={"Origin": origin, "Content-Type": "application/json"})
    with opener.open(req, timeout=3) as r:
        return json.load(r)


def running(url):
    try:
        cards = call(url, "/board.json").get("cards", [])
        return sum(1 for c in cards if c.get("column") == "running")
    except (OSError, ValueError, AttributeError):
        return 0


def quit_server(url):
    try:
        call(url, "/quit", "POST")
    except (OSError, ValueError):
        pass


def answers(host, port):
    try:
        socket.create_connection((host, port), 1).close()
        return True
    except OSError:
        return False


def main():
    url = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8650/"
    design = sys.argv[2:6] if len(sys.argv) >= 6 else None
    QApplication.setApplicationName("hi-ai")
    QApplication.setDesktopFileName("hi-ai-window")
    app = QApplication(["hi-ai"])
    probe = QLocalSocket()
    probe.connectToServer(SOCKET)
    if probe.waitForConnected(300):
        probe.write(b"show")
        probe.flush()
        # the open window hangs up once it took the message, so the message never dies with this process
        probe.waitForDisconnected(2000)
        return 0
    app.setQuitOnLastWindowClosed(False)
    colours(app, design)
    data = os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share")
    icon = os.path.join(data, "icons/hicolor/scalable/apps/hi-ai.svg")
    app.setWindowIcon(QIcon(icon))
    profile = QWebEngineProfile("hi-ai", app)
    # no disk cache: a new hi.ai build shows its new pages at once
    profile.setHttpCacheType(QWebEngineProfile.HttpCacheType.MemoryHttpCache)
    win = Window(profile, url, design and design[1])
    server = QLocalServer()
    QLocalServer.removeServer(SOCKET)
    server.listen(SOCKET)

    # "show" from a second start, "quit" from the server when hi.ai stops (tray Quit, Ctrl-C, the X here),
    # "icon" from the server once a new design repainted the icon file; "design <id> <ground> <ink> <signal>" on every
    # new pick. An old window knows neither and ignores both
    def incoming():
        while server.hasPendingConnections():
            c = server.nextPendingConnection()

            def read(c=c):
                msg = bytes(c.readAll())
                if msg.startswith(b"show"):
                    win.bring()
                elif msg.startswith(b"icon"):
                    # a new QIcon reads the file again; the old one keeps the old design
                    app.setWindowIcon(QIcon(icon))
                elif msg.startswith(b"design"):
                    parts = msg.decode().split()
                    if len(parts) == 5:
                        colours(app, parts[1:])
                        win.page().setBackgroundColor(QColor(parts[2]))
                elif msg.startswith(b"quit"):
                    win.quitting = True
                    win.close()
                    app.quit()
                c.disconnectFromServer()
            # the message may be here already or still on its way: react to it, never wait a fixed time
            c.readyRead.connect(read)
            c.disconnected.connect(c.deleteLater)
            if c.bytesAvailable():
                read()

    server.newConnection.connect(incoming)
    u, misses = urlsplit(url), [0]

    def check():
        misses[0] = 0 if answers(u.hostname, u.port or 80) else misses[0] + 1
        if misses[0] >= 2:
            win.quitting = True
            win.close()
            app.quit()

    t = QTimer(app)
    t.timeout.connect(check)
    t.start(3000)
    # show the window once the first page is drawn, so it opens finished instead of filling in
    shown = [False]

    def first(_ok=True):
        if not shown[0]:
            shown[0] = True
            win.bring()

    win.loadFinished.connect(first)
    QTimer.singleShot(2500, first)
    return app.exec()


if __name__ == "__main__":
    sys.exit(main())
