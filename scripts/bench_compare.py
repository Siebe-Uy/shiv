#!/usr/bin/env python3
"""Reproducible 3-way Linux/Wayland benchmark for Shiv, Deadlock Mod Manager, and Grimoire.

Measures each app running normally (never closing Shiv for the comparison):
- Startup time from exec to first mapped Wayland window (`hyprctl clients -j`).
- Foreground idle full process-tree memory (PSS, RSS, Anonymous) and NVIDIA GPU VRAM.
- 60 s background idle CPU usage, memory, and GPU VRAM while the app remains open
  on another workspace.

Uses isolated copies of each app's XDG config/cache/data directories under a temp
directory so real user settings and game files are never modified. Tracks all
descendant systemd user scopes (including Electron apps that migrate their main
process into `app-<name>-<pid>.scope`).
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

UID = os.getuid()
RUNTIME_DIR = os.environ.get("XDG_RUNTIME_DIR") or f"/run/user/{UID}"


def _hypr_signature() -> str:
    sig = os.environ.get("HYPRLAND_INSTANCE_SIGNATURE")
    if sig:
        return sig
    hypr_dir = Path(RUNTIME_DIR) / "hypr"
    entries = sorted(p.name for p in hypr_dir.iterdir() if p.is_dir())
    if not entries:
        raise RuntimeError(f"no Hyprland instance found in {hypr_dir}")
    return entries[0]


def _base_env() -> dict[str, str]:
    env = {
        "PATH": os.environ.get("PATH", "/run/current-system/sw/bin:/usr/bin:/bin"),
        "HOME": str(Path.home()),
        "USER": os.environ.get("USER", ""),
        "XDG_RUNTIME_DIR": RUNTIME_DIR,
        "DBUS_SESSION_BUS_ADDRESS": os.environ.get(
            "DBUS_SESSION_BUS_ADDRESS", f"unix:path={RUNTIME_DIR}/bus"
        ),
        "WAYLAND_DISPLAY": os.environ.get("WAYLAND_DISPLAY", "wayland-1"),
        "HYPRLAND_INSTANCE_SIGNATURE": _hypr_signature(),
        "XDG_CURRENT_DESKTOP": "Hyprland",
        "XDG_SESSION_DESKTOP": "Hyprland",
        "XDG_SESSION_TYPE": "wayland",
        "XDG_BACKEND": "wayland",
        "GDK_BACKEND": "wayland",
        "NIXOS_OZONE_WL": "1",
        "ELECTRON_OZONE_PLATFORM_HINT": "wayland",
        "__GLX_VENDOR_LIBRARY_NAME": "nvidia",
    }
    for key in (
        "LD_LIBRARY_PATH",
        "NIX_LD_LIBRARY_PATH",
        "NIX_LD",
        "VK_ICD_FILENAMES",
        "VK_DRIVER_FILES",
    ):
        if key in os.environ:
            env[key] = os.environ[key]
    return env


def hyprctl(env: dict[str, str], *args: str) -> str:
    res = subprocess.run(
        ["hyprctl", *args],
        env=env,
        capture_output=True,
        text=True,
        check=True,
    )
    return res.stdout


def active_workspace(env: dict[str, str]) -> int:
    return int(json.loads(hyprctl(env, "activeworkspace", "-j"))["id"])


def switch_workspace(env: dict[str, str], ws: int) -> None:
    res = subprocess.run(
        ["hyprctl", "eval", f"hl.dispatch(hl.dsp.focus({{ workspace = {ws} }}))"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    if res.returncode != 0:
        subprocess.run(
            ["hyprctl", "dispatch", "workspace", str(ws)],
            env=env,
            capture_output=True,
            text=True,
            check=False,
        )


def hypr_clients(env: dict[str, str]) -> list[dict]:
    return json.loads(hyprctl(env, "clients", "-j"))


def prepare_xdg(base_env: dict[str, str], app: str, root: Path, mode: str) -> dict[str, str]:
    if root.exists():
        shutil.rmtree(root)
    cfg = root / "config"
    cache = root / "cache"
    data = root / "data"
    state = root / "state"
    for d in (cfg, cache, data, state):
        d.mkdir(parents=True, exist_ok=True)

    home = Path.home()
    if mode == "warm":
        if app == "shiv":
            for src, dst in (
                (home / ".config/shiv", cfg / "shiv"),
                (home / ".cache/shiv", cache / "shiv"),
            ):
                if src.is_dir():
                    shutil.copytree(src, dst, symlinks=True)
            lock = cache / "shiv/instance.json"
            if lock.exists():
                lock.unlink()
            settings_path = cfg / "shiv/settings.json"
            if settings_path.is_file():
                s = json.loads(settings_path.read_text())
                s["startup_screen"] = "browse"
                s["show_nsfw_by_default"] = False
                settings_path.write_text(json.dumps(s, indent=2) + "\n")
        elif app == "dmm":
            for src, dst in (
                (
                    home / ".local/share/dev.stormix.deadlock-mod-manager",
                    data / "dev.stormix.deadlock-mod-manager",
                ),
                (
                    home / ".cache/dev.stormix.deadlock-mod-manager",
                    cache / "dev.stormix.deadlock-mod-manager",
                ),
            ):
                if src.is_dir():
                    shutil.copytree(src, dst, symlinks=True)
        elif app == "grimoire":
            src = home / ".config/grimoire"
            dst = cfg / "grimoire"
            if src.is_dir():
                shutil.copytree(
                    src,
                    dst,
                    symlinks=True,
                    ignore=shutil.ignore_patterns("Singleton*"),
                )

    env = dict(base_env)
    env["XDG_CONFIG_HOME"] = str(cfg)
    env["XDG_CACHE_HOME"] = str(cache)
    env["XDG_DATA_HOME"] = str(data)
    env["XDG_STATE_HOME"] = str(state)
    return env


def cgroup_path(unit: str) -> Path:
    return Path(
        f"/sys/fs/cgroup/user.slice/user-{UID}.slice/user@{UID}.service/app.slice/{unit}.scope"
    )


def pid_cgroup_path(pid: int) -> Path | None:
    try:
        raw = Path(f"/proc/{pid}/cgroup").read_text().strip()
        for line in raw.splitlines():
            if line.startswith("0::"):
                return Path("/sys/fs/cgroup" + line[3:])
    except OSError:
        pass
    return None


def cgroup_pids(cgroups: list[Path]) -> list[int]:
    seen: set[int] = set()
    out: list[int] = []
    for cg in cgroups:
        try:
            for line in (cg / "cgroup.procs").read_text().splitlines():
                if line.strip():
                    pid = int(line.strip())
                    if pid not in seen:
                        seen.add(pid)
                        out.append(pid)
        except OSError:
            continue
    return out


def read_cpu_usec(cgroups: list[Path]) -> int:
    total = 0
    for cg in cgroups:
        try:
            for line in (cg / "cpu.stat").read_text().splitlines():
                if line.startswith("usage_usec "):
                    total += int(line.split()[1])
                    break
        except OSError:
            continue
    return total


def read_nvidia_vram_by_pid() -> dict[int, int]:
    res = subprocess.run(["nvidia-smi"], capture_output=True, text=True, check=False)
    out: dict[int, int] = {}
    if res.returncode != 0:
        return out
    pat = re.compile(r"^\|\s+\d+\s+\S+\s+\S+\s+(\d+)\s+\S+\s+.*?\s+(\d+)MiB\s*\|$")
    for line in res.stdout.splitlines():
        m = pat.match(line)
        if m:
            pid = int(m.group(1))
            out[pid] = out.get(pid, 0) + int(m.group(2))
    return out


def sample_tree(cgroups: list[Path]) -> dict[str, object]:
    pids = cgroup_pids(cgroups)
    pss_kb = rss_kb = anon_kb = swap_kb = threads = vram_mib = 0
    vram_map = read_nvidia_vram_by_pid()
    details = []

    for pid in pids:
        try:
            comm = Path(f"/proc/{pid}/comm").read_text().strip()
        except OSError:
            continue

        p_pss = p_rss = p_anon = p_swap = p_threads = 0
        try:
            for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
                if line.startswith("Pss:"):
                    p_pss = int(line.split()[1])
                elif line.startswith("Rss:"):
                    p_rss = int(line.split()[1])
                elif line.startswith("Anonymous:"):
                    p_anon = int(line.split()[1])
                elif line.startswith("Swap:"):
                    p_swap = int(line.split()[1])
        except OSError:
            pass
        try:
            for line in Path(f"/proc/{pid}/status").read_text().splitlines():
                if line.startswith("Threads:"):
                    p_threads = int(line.split()[1])
                    break
        except OSError:
            pass

        p_vram = vram_map.get(pid, 0)
        pss_kb += p_pss
        rss_kb += p_rss
        anon_kb += p_anon
        swap_kb += p_swap
        threads += p_threads
        vram_mib += p_vram
        details.append(
            {
                "pid": pid,
                "comm": comm,
                "pss_mb": round(p_pss / 1024, 1),
                "rss_mb": round(p_rss / 1024, 1),
                "anon_mb": round(p_anon / 1024, 1),
                "vram_mib": p_vram,
                "threads": p_threads,
            }
        )

    return {
        "cgroups": [cg.name for cg in cgroups],
        "procs": len(details),
        "threads": threads,
        "pss_mb": round(pss_kb / 1024, 1),
        "rss_mb": round(rss_kb / 1024, 1),
        "anon_mb": round(anon_kb / 1024, 1),
        "swap_mb": round(swap_kb / 1024, 1),
        "vram_mib": vram_mib,
        "details": details,
    }


def stop_cgroups(env: dict[str, str], cgroups: list[Path], win_pid: int | None) -> None:
    if win_pid is not None:
        try:
            os.kill(win_pid, signal.SIGTERM)
        except OSError:
            pass
    deadline = time.monotonic() + 3.0
    while time.monotonic() < deadline and cgroup_pids(cgroups):
        time.sleep(0.1)
    for cg in cgroups:
        if cg.name.endswith(".scope"):
            subprocess.run(
                ["systemctl", "--user", "stop", cg.name],
                env=env,
                capture_output=True,
                check=False,
            )
            subprocess.run(
                ["systemctl", "--user", "reset-failed", cg.name],
                env=env,
                capture_output=True,
                check=False,
            )


def run_once(
    base_env: dict[str, str],
    app: str,
    binary: str,
    run_idx: int,
    *,
    mode: str,
    fg_secs: int,
    bg_secs: int,
    bench_ws: int,
) -> dict[str, object]:
    orig_ws = active_workspace(base_env)
    unit = f"shiv-bench-{app}-{int(time.time())}-{run_idx}"
    tmp_dir = Path(tempfile.mkdtemp(prefix=f"shiv-bench-{app}-"))
    env = prepare_xdg(base_env, app, tmp_dir, mode)
    cgroups: list[Path] = [cgroup_path(unit)]

    switch_workspace(base_env, bench_ws)
    time.sleep(0.3)
    before_addrs = {c["address"] for c in hypr_clients(base_env)}

    proc = None
    win_pid: int | None = None
    try:
        t0 = time.monotonic()
        proc = subprocess.Popen(
            ["systemd-run", "--user", "--scope", f"--unit={unit}", "--quiet", binary],
            env=env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )

        window_ms: float | None = None
        win_info: dict[str, object] | None = None
        deadline = t0 + 25.0
        while time.monotonic() < deadline:
            for c in hypr_clients(base_env):
                if (
                    c["address"] not in before_addrs
                    and c.get("mapped")
                    and c.get("size", [0, 0])[0] > 50
                    and c.get("size", [0, 0])[1] > 50
                ):
                    window_ms = round((time.monotonic() - t0) * 1000.0, 1)
                    win_pid = c.get("pid")
                    win_info = {
                        "class": c.get("class"),
                        "title": c.get("title"),
                        "size": c.get("size"),
                        "pid": win_pid,
                        "workspace": c.get("workspace", {}).get("id"),
                    }
                    break
            if window_ms is not None:
                break
            time.sleep(0.015)

        if win_pid is not None:
            wcg = pid_cgroup_path(win_pid)
            if wcg is not None and wcg not in cgroups:
                cgroups.append(wcg)

        time.sleep(max(0.0, fg_secs - (time.monotonic() - t0)))

        if win_pid is not None:
            wcg = pid_cgroup_path(win_pid)
            if wcg is not None and wcg not in cgroups:
                cgroups.append(wcg)

        fg_cpu_s = round(read_cpu_usec(cgroups) / 1e6, 3)
        fg_sample = sample_tree(cgroups)

        switch_workspace(base_env, orig_ws)
        time.sleep(5.0)
        cpu0 = read_cpu_usec(cgroups)
        t_bg0 = time.monotonic()
        time.sleep(bg_secs)
        cpu1 = read_cpu_usec(cgroups)
        dt_bg = time.monotonic() - t_bg0
        bg_cpu_s = round((cpu1 - cpu0) / 1e6, 3)
        bg_cpu_pct = round((bg_cpu_s / dt_bg) * 100.0, 3) if dt_bg > 0 else 0.0
        bg_sample = sample_tree(cgroups)

        return {
            "app": app,
            "mode": mode,
            "run": run_idx,
            "window_ms": window_ms,
            "window": win_info,
            "fg_secs": fg_secs,
            "fg_cpu_s": fg_cpu_s,
            "fg": fg_sample,
            "bg_secs": round(dt_bg, 2),
            "bg_cpu_s": bg_cpu_s,
            "bg_cpu_pct_1core": bg_cpu_pct,
            "bg": bg_sample,
        }
    finally:
        stop_cgroups(base_env, cgroups, win_pid)
        if proc is not None:
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        switch_workspace(base_env, orig_ws)
        time.sleep(0.5)
        shutil.rmtree(tmp_dir, ignore_errors=True)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--apps", nargs="+", default=["shiv", "dmm", "grimoire"])
    ap.add_argument("--shiv-bin", default=shutil.which("shiv") or "shiv")
    ap.add_argument(
        "--dmm-bin",
        default=shutil.which("deadlock-mod-manager") or "deadlock-mod-manager",
    )
    ap.add_argument("--grimoire-bin", default=shutil.which("grimoire") or "grimoire")
    ap.add_argument("--mode", choices=["warm", "cold"], default="warm")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--fg-secs", type=int, default=20)
    ap.add_argument("--bg-secs", type=int, default=60)
    ap.add_argument("--ws", type=int, default=9)
    ap.add_argument("--out-json", type=Path, default=None)
    args = ap.parse_args()

    bins = {
        "shiv": args.shiv_bin,
        "dmm": args.dmm_bin,
        "grimoire": args.grimoire_bin,
    }
    base_env = _base_env()
    results = []
    for app in args.apps:
        for run_idx in range(1, args.runs + 1):
            print(f"==> {app} ({args.mode}, run {run_idx}/{args.runs})", flush=True)
            r = run_once(
                base_env,
                app,
                bins[app],
                run_idx,
                mode=args.mode,
                fg_secs=args.fg_secs,
                bg_secs=args.bg_secs,
                bench_ws=args.ws,
            )
            results.append(r)
            fg = r["fg"]
            bg = r["bg"]
            print(
                f"    win={r['window_ms']}ms | "
                f"FG PSS={fg['pss_mb']}MB RSS={fg['rss_mb']}MB VRAM={fg['vram_mib']}MiB procs={fg['procs']} | "
                f"BG({r['bg_secs']}s) PSS={bg['pss_mb']}MB VRAM={bg['vram_mib']}MiB cpu={r['bg_cpu_s']}s ({r['bg_cpu_pct_1core']}%)",
                flush=True,
            )

    if args.out_json:
        args.out_json.parent.mkdir(parents=True, exist_ok=True)
        args.out_json.write_text(json.dumps(results, indent=2) + "\n")

    print("\n=== MEDIANS ===")
    for app in args.apps:
        rows = [r for r in results if r["app"] == app]
        wins = [r["window_ms"] for r in rows if r["window_ms"] is not None]
        print(
            f"{app:10s} | win={statistics.median(wins) if wins else None}ms | "
            f"FG PSS={statistics.median(r['fg']['pss_mb'] for r in rows):.1f}MB "
            f"RSS={statistics.median(r['fg']['rss_mb'] for r in rows):.1f}MB "
            f"VRAM={statistics.median(r['fg']['vram_mib'] for r in rows):.0f}MiB | "
            f"BG PSS={statistics.median(r['bg']['pss_mb'] for r in rows):.1f}MB "
            f"RSS={statistics.median(r['bg']['rss_mb'] for r in rows):.1f}MB "
            f"VRAM={statistics.median(r['bg']['vram_mib'] for r in rows):.0f}MiB "
            f"BG CPU={statistics.median(r['bg_cpu_s'] for r in rows):.3f}s "
            f"({statistics.median(r['bg_cpu_pct_1core'] for r in rows):.3f}%)"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
