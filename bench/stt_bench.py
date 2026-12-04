#!/usr/bin/env python3
"""Headless STT benchmark: `say` renders technical sentences (WAV and M4A), `verbatim transcribe --json`
runs the app's pipeline on each, and this script reports WER and latency per engine, with and without
the shared vocabulary. Audio goes to a temp dir that is deleted afterwards.

usage: bench/stt_bench.py [path/to/verbatim] [--runs N]
"""
import json, re, statistics, subprocess, sys, tempfile, os

SENTENCES = [
    "Ask the agent to open a PR from the feature worktree, then rerun CI before the code review.",
    "The Raspberry Pi and the UR5 arm report to ROS 2 through the MQTT bridge.",
    "Build it with the Rust SDK on Azure, sign in with Entra ID, and reach the lab over Tailscale.",
    "The robot lost localization near the loading dock, so Priya filed a bug in Jira.",
    "Rebase the integration branch on main, push both PRs, and ask the reviewer for a parity run.",
]


def words(s):
    return re.sub(r"[^\w\s]", " ", s.lower().replace("-", " ")).split()


def edits(ref, hyp):
    d = list(range(len(hyp) + 1))
    for i, r in enumerate(ref, 1):
        prev, d[0] = d[0], i
        for j, h in enumerate(hyp, 1):
            prev, d[j] = d[j], min(d[j] + 1, d[j - 1] + 1, prev + (r != h))
    return d[-1]


def main():
    args = sys.argv[1:]
    runs = 1
    if "--runs" in args:
        i = args.index("--runs")
        runs = int(args[i + 1])
        del args[i : i + 2]
    exe = args[0] if args else "target/release/verbatim"
    with tempfile.TemporaryDirectory(prefix="verbatim-bench-") as tmp:
        files = []
        for n, s in enumerate(SENTENCES, 1):
            wav, m4a = os.path.join(tmp, f"s{n}.wav"), os.path.join(tmp, f"s{n}.m4a")
            subprocess.run(["say", "-o", wav, "--data-format=LEI16@22050", s], check=True)
            subprocess.run(["say", "-o", m4a, "--file-format=m4af", s], check=True)
            files += [(n, "wav", wav), (n, "m4a", m4a)]
        rows = {}
        for engine in ("mai", "fast"):
            for phrases in (True, False):
                key = (engine, phrases)
                rows[key] = {"err": 0, "ref": 0, "ms": [], "hyps": {}}
                for _ in range(runs):
                    for n, fmt, path in files:
                        cmd = [exe, "transcribe", path, "--engine", engine, "--json"] + ([] if phrases else ["--no-phrases"])
                        out = subprocess.run(cmd, capture_output=True, text=True)
                        if out.returncode != 0:
                            print(f"FAILED {engine} phrases={phrases} {fmt} s{n}: {out.stderr.strip()}", file=sys.stderr)
                            continue
                        j = json.loads(out.stdout)
                        ref, hyp = words(SENTENCES[n - 1]), words(j["text"])
                        rows[key]["err"] += edits(ref, hyp)
                        rows[key]["ref"] += len(ref)
                        rows[key]["ms"].append(j["request_ms"])
                        rows[key]["hyps"][(n, fmt)] = j["text"]
        print("| Engine | Vocabulary | WER | Errors / words | Request latency median (min-max) |")
        print("|---|---|---|---|---|")
        for (engine, phrases), r in rows.items():
            name = "MAI-Transcribe-2" if engine == "mai" else "Fast Transcription"
            ms = r["ms"] or [0]
            print(f"| {name} | {'on' if phrases else 'off'} | {100 * r['err'] / max(r['ref'], 1):.1f}% | {r['err']} / {r['ref']} | {statistics.median(ms) / 1000:.2f} s ({min(ms) / 1000:.2f}-{max(ms) / 1000:.2f}) |")
        print()
        for (engine, phrases), r in rows.items():
            for (n, fmt), hyp in sorted(r["hyps"].items()):
                if words(hyp) != words(SENTENCES[n - 1]):
                    print(f"- {engine} vocab={'on' if phrases else 'off'} s{n}.{fmt}: {hyp}")


if __name__ == "__main__":
    main()
