"""Has TalkBack read the app on an emulator, and prints what it says.

python3 android.py <package> <out dir> <page>=<steps>...
Steps: next, press, until:<words>,<or others> (swipe until it says one; an underscore is a space), type:<text>,
key:<name>, wait:<ms>, shot:<name>; *n repeats one.
"""

import pathlib
import queue
import re
import socket
import subprocess
import sys
import threading
import time

package, out, *pages = sys.argv[1:]
TALKBACK = "com.google.android.marvin.talkback"
SERVICE = f"{TALKBACK}/{TALKBACK}.TalkBackService"
heard = queue.Queue()


def adb(*args, **more):
    return subprocess.run(["adb", *args], capture_output=True, text=True, **more).stdout.strip()


def shell(command):
    return adb("shell", command)


class Finger:
    """Touches go in through the emulator's console: those of `adb shell input` pass TalkBack by."""

    def __init__(self):
        self.socket = socket.create_connection(("localhost", 5554))
        self.answer()
        token = pathlib.Path.home().joinpath(".emulator_console_auth_token").read_text().strip()
        self.say(f"auth {token}")
        size = re.search(r"(\d+)x(\d+)", shell("wm size"))
        self.width, self.height = int(size[1]), int(size[2])

    def answer(self):
        text = ""
        while "OK" not in text and "KO" not in text:
            text += self.socket.recv(4096).decode()
        return text

    def say(self, line):
        self.socket.sendall(f"{line}\n".encode())
        return self.answer()

    def at(self, x, y, down):
        self.say(f"event mouse {int(x * self.width)} {int(y * self.height)} 0 {int(down)}")

    def swipe(self):
        for step in range(9):
            self.at(0.25 + step * 0.06, 0.5, True)
            time.sleep(0.012)
        self.at(0.73, 0.5, False)

    def double_tap(self):
        for _ in range(2):
            self.at(0.5, 0.5, True)
            time.sleep(0.04)
            self.at(0.5, 0.5, False)
            time.sleep(0.09)


def listen():
    lines = subprocess.Popen(
        ["adb", "logcat", "-v", "raw", "-T", "1", "-s", "HEARD:I"], stdout=subprocess.PIPE, text=True
    )
    for line in lines.stdout:
        if not line.startswith("-----"):
            heard.put(line.rstrip("\n"))


def words(quiet=1.0, most=8.0):
    """What is said until it has been quiet for a while."""
    said, end = [], time.time() + most
    while time.time() < end:
        try:
            said.append(heard.get(timeout=quiet))
        except queue.Empty:
            break
    return said


pathlib.Path(out).mkdir(parents=True, exist_ok=True)
print("Android", shell("getprop ro.build.version.release"), "|", shell(f"dumpsys package {TALKBACK} | grep versionName"))
if not shell(f"pm path {TALKBACK}"):
    sys.exit("no TalkBack in this image")
shell("settings put secure tts_default_synth dev.leptoskit.hear")
for permission in ["POST_NOTIFICATIONS", "READ_PHONE_STATE"]:
    shell(f"pm grant {TALKBACK} android.permission.{permission}")
threading.Thread(target=listen, daemon=True).start()
shell(f"settings put secure enabled_accessibility_services {SERVICE}")
shell("settings put secure accessibility_enabled 1")
time.sleep(15)
print("at the start:", words())
shell("input keyevent KEYCODE_HOME")
time.sleep(3)
finger = Finger()

for page in pages:
    name, steps = page.split("=", 1)
    print(f"\n## {name}", flush=True)
    words()
    shell(f"am force-stop {package}")
    shell(f"monkey -p {package} -c android.intent.category.LAUNCHER 1")
    time.sleep(8)
    print("opened:", words())
    for step in steps.split():
        what, _, times = step.partition("*")
        for _ in range(int(times or 1)):
            verb, _, more = what.partition(":")
            if verb == "next":
                finger.swipe()
            elif verb == "press":
                finger.double_tap()
            elif verb == "tap":
                shell(f"input tap {more.replace(':', ' ')}")
            elif verb == "log":
                print(shell("logcat -d -v time -s LKHINT:I | grep -v beginning | cut -c1-330 | tail -60"), flush=True)
                shell("logcat -b main -c")
                continue
            elif verb == "type":
                shell(f"input text {more}")
            elif verb == "key":
                shell(f"input keyevent KEYCODE_{more}")
            elif verb == "fill":
                # Offers a saved address for the field with focus, as a password manager does.
                shell("settings put secure autofill_service dev.leptoskit.hear/dev.leptoskit.hear.Fill")
                print("autofill:", shell("settings get secure autofill_service"), flush=True)
                continue
            elif verb == "filled":
                print(shell("logcat -d -v time -s HEARFILL:I | tail -5"), flush=True)
                print(shell("dumpsys window windows | grep -iE 'Window #.*(popup|autofill)' | cut -c1-200"), flush=True)
                continue
            elif verb == "tree":
                # The views on the screen, as Android draws them and as it tells them to a screen reader.
                print(shell(f"dumpsys activity {package} | sed -n '/View Hierarchy/,/Looper/p' | cut -c1-220 | head -150"), flush=True)
                shell("uiautomator dump /sdcard/tree.xml")
                for node in re.findall(r"<node [^>]*>", shell("cat /sdcard/tree.xml")):
                    say = dict(re.findall(r'([a-z-]+)="([^"]*)"', node))
                    print(say["class"].split(".")[-1], say["bounds"], repr(say["text"]), repr(say["content-desc"]), "focusable" * (say["focusable"] == "true"), "clickable" * (say["clickable"] == "true"), "scrollable" * (say["scrollable"] == "true"), flush=True)
                continue
            elif verb == "ime":
                # The field that has the keyboard, and what its Enter key does.
                print(shell("dumpsys input_method | grep -E 'mCurAttribute|imeOptions=|fieldId=|mInputShown|mServedView=' | cut -c1-200 | head -12"), flush=True)
                print(shell(f"dumpsys activity {package} | grep -E ' \\{{?.*[. ]F' | grep EditText | cut -c1-200"), flush=True)
                continue
            elif verb == "wait":
                time.sleep(int(more) / 1000)
            elif verb == "shot":
                with open(f"{out}/{more}.png", "wb") as picture:
                    subprocess.run(["adb", "exec-out", "screencap", "-p"], stdout=picture)
                continue
            elif verb == "until":
                wanted, said, swipes = more.replace("_", " ").split(","), [], 0
                while not any(want in one for want in wanted for one in said) and swipes < 70:
                    finger.swipe()
                    said = words(0.7, 4)
                    swipes += 1
                print(what, "->", said, "after", swipes, flush=True)
                continue
            print(what.ljust(14), words(), flush=True)
            if verb == "windows":
                print(shell(f"dumpsys window windows | grep -E 'Window #|[^a-zA-Z]frame=|isVisible|mAttrs=.*(ty|flags)' | grep -A3 -E '{package}|InputMethod|Popup' | cut -c1-240"))
    running = shell(f"pidof {package}")
    print("still running:", bool(running))
shell("settings delete secure enabled_accessibility_services")
