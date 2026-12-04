#!/usr/bin/env python3
"""Memory/CPU profile of a Verbatim build with a simulated microphone and hidden UI (nothing on screen,
no focus change, no sound; the live app is not touched).

usage: profile.py <verbatim binary> <instance-tag> <minutes> [--idle 60]
The instance tag selects the separate config/history/ctl channel ("dev" for VERBATIM_INSTANCE=dev builds,
"base" for the patched v0.1 baseline). Prints one JSON line per checkpoint.
"""
import json, os, re, subprocess, sys, time

exe, tag, minutes = sys.argv[1], sys.argv[2], float(sys.argv[3])
idle = int(sys.argv[sys.argv.index("--idle") + 1]) if "--idle" in sys.argv else 0
SPEED = 30.0  # simulated minutes per 2 s
env = dict(os.environ, VERBATIM_INSTANCE=tag, VERBATIM_SIMULATE_MIC="/tmp/prof/block48s.wav", VERBATIM_SIMULATE_SPEED=str(SPEED))
log = os.path.expanduser(f"~/Library/Logs/Verbatim-{tag}.log")
start_lines = sum(1 for _ in open(log)) if os.path.exists(log) else 0

def fp(pid):
    out = subprocess.run(["footprint", "-p", str(pid)], capture_output=True, text=True).stdout
    cur = re.search(r"phys_footprint:\s+([\d.]+) (\w+)", out)
    peak = re.search(r"phys_footprint_peak:\s+([\d.]+) (\w+)", out)
    mb = lambda m: round(float(m.group(1)) * (1024 if m.group(2) == "GB" else 1 / 1024 if m.group(2) == "KB" else 1), 1) if m else None
    rss = int(subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True).stdout.strip() or 0) // 1024
    return {"footprint_mb": mb(cur), "peak_mb": mb(peak), "rss_mb": rss}

def cpu(pid):
    u, s = subprocess.run(["ps", "-o", "utime=,stime=", "-p", str(pid)], capture_output=True, text=True).stdout.split()
    f = lambda t: sum(float(x) * 60 ** i for i, x in enumerate(reversed(t.split(":"))))
    return f(u) + f(s)

def ctl(*a):
    subprocess.run([exe, "ctl", *a], env=env, check=True)

def report(label, pid, **kw):
    print(json.dumps({"phase": label, **fp(pid), **kw}), flush=True)

app = subprocess.Popen([exe], env=env, stdout=subprocess.DEVNULL, stderr=open(log, "a"))
pid = app.pid
time.sleep(15)
report("idle after launch", pid)
if idle:
    c0 = cpu(pid); time.sleep(idle); c1 = cpu(pid)
    report(f"idle {idle}s", pid, cpu_pct=round(100 * (c1 - c0) / idle, 3))
ctl("toggle")
t0 = time.time()
for m in [1, 5, 15, 30, 60]:
    if m > minutes:
        break
    time.sleep(max(0, t0 + m * 60 / SPEED - time.time()))
    report(f"recording {m} min", pid)
time.sleep(max(0, t0 + minutes * 60 / SPEED - time.time()))
ctl("toggle")
ts = time.time(); worst = 0
while time.time() - ts < 120:
    r = fp(pid); worst = max(worst, r["footprint_mb"] or 0)
    lines = open(log).read().splitlines()[start_lines:]
    if any(" ok engine=" in l or " error after " in l for l in lines):
        break
    time.sleep(0.2)
done = [l for l in open(log).read().splitlines()[start_lines:] if " ok engine=" in l or " error after " in l]
report("transcribed", pid, max_sampled_mb=worst, stop_to_text=(done[-1].split("stop_to_text_ms=")[-1].split()[0] if done and "stop_to_text_ms" in done[-1] else done[-1][-80:] if done else None))
time.sleep(3)
ctl("close")
time.sleep(10)
report("10 s after closing the result", pid)
c0 = cpu(pid); time.sleep(30); c1 = cpu(pid)
report("idle 30 s later", pid, cpu_pct=round(100 * (c1 - c0) / 30, 3))
app.terminate(); app.wait()
