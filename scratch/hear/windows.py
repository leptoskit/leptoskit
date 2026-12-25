"""Starts NVDA and the app, presses keys, and prints what NVDA says to each.

windows.py <app.exe> <out dir> <page>=<steps>...
A step is a key such as tab, shift+tab, nvda+num3, with *n to repeat it, or
shot:<name>. Each page starts the app again."""
import ctypes, glob, os, re, subprocess, sys, time
from ctypes import wintypes

sys.stdout.reconfigure(encoding='utf-8')
user32 = ctypes.WinDLL('user32', use_last_error=True)

class KI(ctypes.Structure):
    _fields_ = [('wVk', wintypes.WORD), ('wScan', wintypes.WORD), ('dwFlags', wintypes.DWORD),
                ('time', wintypes.DWORD), ('dwExtraInfo', ctypes.c_size_t)]

class MI(ctypes.Structure):
    _fields_ = [('dx', wintypes.LONG), ('dy', wintypes.LONG), ('mouseData', wintypes.DWORD),
                ('dwFlags', wintypes.DWORD), ('time', wintypes.DWORD), ('dwExtraInfo', ctypes.c_size_t)]

class U(ctypes.Union):
    _fields_ = [('ki', KI), ('mi', MI)]

class INPUT(ctypes.Structure):
    _fields_ = [('type', wintypes.DWORD), ('u', U)]

# name: (virtual key, extended)
KEYS = dict(tab=(9, 0), space=(32, 0), enter=(13, 0), escape=(27, 0), shift=(16, 0), ctrl=(17, 0), alt=(18, 0),
            nvda=(0x2D, 1), left=(0x25, 1), up=(0x26, 1), right=(0x27, 1), down=(0x28, 1), home=(0x24, 1), end=(0x23, 1),
            pageup=(0x21, 1), pagedown=(0x22, 1),
            num1=(0x23, 0), num2=(0x28, 0), num3=(0x22, 0), num4=(0x25, 0), num5=(0x0C, 0), num6=(0x27, 0),
            num7=(0x24, 0), num8=(0x26, 0), num9=(0x21, 0), numenter=(13, 1), numminus=(0x6D, 0))

def send(name, up):
    vk, extended = KEYS[name] if name in KEYS else (ord(name.upper()), 0)
    flags = (1 if extended else 0) | (2 if up else 0)
    event = INPUT(1, U(ki=KI(vk, user32.MapVirtualKeyW(vk, 0), flags, 0, 0)))
    if user32.SendInput(1, ctypes.byref(event), ctypes.sizeof(INPUT)) != 1:
        print('SendInput failed', ctypes.get_last_error(), flush=True)

def press(combo):
    names = combo.split('+')
    for name in names: send(name, False); time.sleep(.03)
    for name in reversed(names): send(name, True); time.sleep(.03)

app, out = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
os.makedirs(out, exist_ok=True)
log = os.path.join(out, 'nvda.log')
position = 0

def said(wait=1.0):
    global position
    time.sleep(wait)
    if not os.path.exists(log): return ['no log yet']
    with open(log, encoding='utf-8', errors='replace') as file:
        file.seek(position); text = file.read(); position = file.tell()
    lines = re.findall(r'^Speaking (.*)$', text, re.M)
    errors = re.findall(r'^(ERROR .*)$', text, re.M)
    clean = []
    for line in lines:
        words = re.findall(r"'((?:[^'\\]|\\.)*)'|\"((?:[^\"\\]|\\.)*)\"", re.sub(r"LangChangeCommand ?\([^)]*\)", '', line))
        clean.append(' | '.join(a or b for a, b in words if (a or b).strip()) or line)
    return clean + errors[:2]

def shot(name):
    path = os.path.join(out, name + '.png')
    subprocess.run(['powershell', '-NoProfile', '-Command',
        "Add-Type -AssemblyName System.Windows.Forms,System.Drawing;$b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds;"
        "$i=New-Object System.Drawing.Bitmap $b.Width,$b.Height;$g=[System.Drawing.Graphics]::FromImage($i);"
        "$g.CopyFromScreen(0,0,0,0,$i.Size);$i.Save('" + path + "')"])

def front(process):
    """Puts the app's window in front, which Windows refuses a program that isn't in front itself, unless Alt is down."""
    found = []
    def each(hwnd, _):
        pid = wintypes.DWORD(); user32.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
        if pid.value == process.pid and user32.IsWindowVisible(hwnd): found.append(hwnd)
        return True
    user32.EnumWindows(ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)(each), 0)
    print('windows', found, 'in front', user32.GetForegroundWindow(), flush=True)
    if found and user32.GetForegroundWindow() not in found:
        send('alt', False); user32.SetForegroundWindow(wintypes.HWND(found[0])); send('alt', True); time.sleep(1)
        print('now in front', user32.GetForegroundWindow(), flush=True)
    return bool(found) and user32.GetForegroundWindow() in found

nvda = subprocess.Popen([r'C:\nvda\nvda.exe', '--log-level=12', '--log-file=' + log, '--minimal'])
for _ in range(60):
    time.sleep(1)
    if os.path.exists(log) and 'NVDA initialized' in open(log, encoding='utf-8', errors='replace').read(): break
print('NVDA', nvda.poll(), os.path.exists(log), 'says at its start:', said(), flush=True)
if not os.path.exists(log):
    for path in glob.glob(os.path.join(os.environ['TEMP'], 'nvda*')) + glob.glob(out + '/*'): print(path)
    subprocess.run(['tasklist'])
    sys.exit('NVDA wrote no log')

unheard = []
for page in sys.argv[3:]:
    name, steps = page.split('=', 1)
    print('\n## ' + name, flush=True)
    process = subprocess.Popen([app], env=dict(os.environ, RUST_BACKTRACE='1'), cwd=os.path.dirname(os.path.abspath(app)))
    time.sleep(6)
    if not front(process): unheard.append(name)
    print('opened:', said(), 'exit', process.poll(), flush=True)
    for step in steps.split():
        if step.startswith('shot:'): shot(step[5:]); continue
        match = re.match(r'(.+)\*(\d+)$', step)
        key, times = (match[1], int(match[2])) if match else (step, 1)
        for _ in range(times):
            press(key); print(f'{key:12}', said(), flush=True)
    print('exit', process.poll(), flush=True)
    if process.poll() is not None: unheard.append(name)
    process.terminate(); process.wait(); time.sleep(1); said(.2)
subprocess.run([r'C:\nvda\nvda.exe', '-q'])
if unheard: sys.exit('the app was not open or not in front on: ' + ', '.join(sorted(set(unheard))))
