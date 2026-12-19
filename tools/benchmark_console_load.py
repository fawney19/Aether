"""Run a bounded, closed-loop console workload against disposable services.

Build the release gateway first or run make benchmark-console-load. The runner
does not accept a server address, a database address or existing credentials.
"""
import argparse
import json
import math
import multiprocessing
import runpy
import signal
import statistics
import time
import uuid
from collections import Counter, defaultdict
from concurrent.futures import ProcessPoolExecutor, ThreadPoolExecutor
from http.client import HTTPConnection
from pathlib import Path
from threading import BrokenBarrierError
from urllib.parse import urlsplit

benchmark = runpy.run_path(str(Path(__file__).with_name("benchmark_console.py")))
console = benchmark["console"]
query = benchmark["database_query"]
ACCOUNTS = 32
TASKS_PER_ACCOUNT = 3125
WORKLOAD = (
    ("profile", "GET", "/api/users/me?include_modules=true"),
    ("tasks", "GET", "/api/users/me/tasks?page_size=20"),
    ("balance", "GET", "/api/wallet/balance"),
    ("inbox", "GET", "/api/announcements/users/me/required-unread?include_count=true"),
    ("history", "GET", "/api/users/me/tasks?status=completed&page=11&page_size=20"),
    ("ledger", "GET", "/api/wallet/transactions?limit=20"),
    ("save", "PUT", "/api/users/me/preferences"),
    ("read_back", "GET", "/api/users/me/preferences"),
)


def prepare(base, password, pg):
    admin = console["Client"](base)
    admin.login(console["ADMIN"], password)
    admin.post("/api/announcements", {
        "title": "Local notice", "content": "Temporary benchmark", "type": "info", "requires_ack": True,
    }, (200, 201))

    def account(index):
        name = f"reader{index:03d}"
        secret = console["password"]()
        # Account creation happens outside the measured workload. Each user
        # signs in normally and receives an independent device and session.
        user = admin.post("/api/admin/users", {"username": name, "password": secret}, (200, 201))
        client = console["Client"](base)
        identity = client.login(name, secret)
        assert identity["id"] == user["id"]
        return client, str(uuid.UUID(user["id"])), client.get("/api/wallet/balance")["wallet"]["id"]

    users = [account(index) for index in range(ACCOUNTS)]
    admin.logout()
    owners = ",".join(f"({n},'{user_id}')" for n, (_, user_id, _) in enumerate(users))
    query(pg, f"""
        CREATE EXTENSION IF NOT EXISTS pg_stat_statements;
        INSERT INTO users (id, username, email_verified)
        SELECT 'background-'||n, 'background'||n, false FROM generate_series(1,10000) n;
        INSERT INTO video_tasks
          (id, user_id, short_id, request_id, model, prompt, client_api_format,
           provider_api_format, status, progress_percent, created_at, updated_at)
        SELECT 'row-'||idx||'-'||n, owner_id, 'l'||idx||'-'||n, 'req-'||idx||'-'||n,
           'local', 'private', 'openai:video', 'openai:video', 'completed', 100,
           NOW() - n * INTERVAL '1 minute', NOW() - n * INTERVAL '1 minute'
        FROM (VALUES {owners}) owners(idx, owner_id)
        CROSS JOIN generate_series(1, {TASKS_PER_ACCOUNT}) n;
        ANALYZE users;
        ANALYZE video_tasks;
    """)
    return users


def validate(label, body, user, index, prefs):
    if label == "profile":
        assert body["id"] == user[1] and body["role"] == "user" and "user_modules" in body
    elif label in ("tasks", "history"):
        offset = 200 if label == "history" else 0
        assert body["pagination"]["offset"] == offset and body["has_more"]
        assert [item["id"] for item in body["items"]] == [
            f"row-{index}-{n}" for n in range(offset + 1, offset + 21)
        ]
        assert all("prompt" not in item and "user_id" not in item for item in body["items"])
    elif label == "balance":
        assert body["wallet"]["id"] == user[2]
    elif label == "inbox":
        assert body["unread_count"] == 1 and len(body["items"]) == 1
    elif label == "ledger":
        assert body["total"] == len(body["items"])
    elif label == "read_back":
        assert all(body[key] == value for key, value in prefs.items())
    elif label != "save":
        raise AssertionError("Unknown workload operation")


def summary(samples):
    elapsed = sorted(samples)
    return {
        "requests": len(elapsed),
        "mean_ms": round(statistics.mean(elapsed), 3),
        **{f"p{p}_ms": round(elapsed[math.ceil(p * len(elapsed) / 100) - 1], 3) for p in (50, 95, 99)},
        "max_ms": round(elapsed[-1], 3),
    }


def init_process(ready, begin):
    # One barrier before resetting SQL statistics, one to release the clients.
    global warmed, measure
    warmed, measure = ready, begin


def group(slots, users, cycles):
    # Separate interpreters keep JSON checks and the Python GIL from serializing
    # all 128 connections. The parent hands off only temporary in-memory data.
    def worker(slot):
        index = slot % len(users)
        user = users[index]
        base, device, token = user[0]
        url = urlsplit(base)
        assert url.hostname == "127.0.0.1" and url.port
        conn = HTTPConnection(url.hostname, url.port, timeout=15)
        headers = {"Origin": base, "X-Client-Device-Id": device,
                   "Content-Type": "application/json", "Authorization": "Bearer " + token}
        # Multiple tabs for one user save the same settings. Different users
        # have different values, so a leaked response fails the read-back.
        prefs = {"language": "en-US", "timezone": "UTC", "theme": "dark" if index % 2 else "light"}
        data = json.dumps(prefs).encode()
        timings = defaultdict(list)
        statuses = Counter()
        try:
            for cycle in range(cycles + 1):
                if cycle == 1:
                    warmed.wait()
                    measure.wait()
                    first = time.perf_counter()
                    cpu = time.thread_time()
                # Stagger the start of each tab while keeping save before read.
                split = slot % (len(WORKLOAD) - 1)
                for label, method, path in WORKLOAD[split:] + WORKLOAD[:split]:
                    before = time.perf_counter()
                    conn.request(method, path, data if method == "PUT" else None, headers)
                    response = conn.getresponse()
                    raw = response.read()
                    elapsed = (time.perf_counter() - before) * 1000
                    if response.status != 200:
                        raise AssertionError(f"{label} returned HTTP {response.status}")
                    validate(label, json.loads(raw), user, index, prefs)
                    if cycle:
                        timings[label].append(elapsed)
                        statuses[response.status] += 1
            return timings, statuses, first, time.perf_counter(), time.thread_time() - cpu
        except BaseException:
            warmed.abort()
            measure.abort()
            raise
        finally:
            conn.close()

    with ThreadPoolExecutor(max_workers=len(slots)) as pool:
        return list(pool.map(worker, slots))


def run_stage(pg, users, concurrency, cycles):
    ctx = multiprocessing.get_context("spawn")
    processes = min(8, math.ceil(concurrency / 8))
    ready = ctx.Barrier(concurrency + 1, timeout=60)
    begin = ctx.Barrier(concurrency + 1, timeout=60)
    sessions = [((client.base, client.device, client.token), owner, wallet) for client, owner, wallet in users]
    with ProcessPoolExecutor(max_workers=processes, mp_context=ctx, initializer=init_process,
                             initargs=(ready, begin)) as pool:
        futures = [pool.submit(group, range(i, concurrency, processes), sessions, cycles)
                   for i in range(processes)]
        try:
            ready.wait()
            query(pg, "SELECT pg_stat_statements_reset()")
            begin.wait()
        except BaseException:
            ready.abort()
            begin.abort()
            for future in futures:
                try:
                    future.result()
                except BrokenBarrierError:
                    pass
            raise
        workers = [row for future in futures for row in future.result()]
    duration = max(row[3] for row in workers) - min(row[2] for row in workers)
    cpu = sum(row[4] for row in workers)
    timings, statuses = defaultdict(list), Counter()
    for samples, codes, *_ in workers:
        for name, values in samples.items():
            timings[name].extend(values)
        statuses.update(codes)
    overall = summary([value for values in timings.values() for value in values])
    count = concurrency * cycles * len(WORKLOAD)
    assert statuses == {200: count} and count == overall["requests"]
    # Count only the two page queries. Scheduled maintenance can also touch
    # video_tasks while this test runs.
    rows = query(pg, r"""
        SELECT sum(calls)::bigint, round(sum(total_exec_time)::numeric / sum(calls), 3),
               round(sum(shared_blks_hit + shared_blks_read)::numeric / sum(calls), 2)
        FROM pg_stat_statements WHERE query ~* '^\s*SELECT\s'
          AND query ~* '\mFROM\s+video_tasks\s' AND query ~* 'ORDER BY created_at DESC'
          AND query NOT ILIKE '%pg_stat_statements%';
    """).split("|")
    assert int(rows[0]) == 2 * cycles * concurrency
    # A full scan and sort of one owner's 3,125 rows used over 2,700
    # buffers per call. Check query work instead of machine-specific latency.
    assert 0 < float(rows[2]) < 500, f"Unexpected buffers per task page: {rows[2]}"
    return dict(overall, concurrency=concurrency, accounts=min(concurrency, len(users)),
                seconds=round(duration, 3), requests_per_second=round(count / duration, 1),
                client_processes=processes, client_cpu_cores=round(cpu / duration, 2), statuses=dict(statuses),
                tasks_sql={"calls": int(rows[0]), "mean_ms": float(rows[1]), "blocks_per_call": float(rows[2])},
                operations={label: summary(values) for label, values in sorted(timings.items())})


def main():
    if not __debug__:
        raise SystemExit("Run with assertions enabled")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cycles", type=int, default=32, choices=range(1, 101), metavar="1..100")
    parser.add_argument("--levels", type=int, nargs="+", default=[1, 8, 32, 64, 128],
                        choices=(1, 8, 16, 32, 64, 96, 128))
    options = parser.parse_args()
    with console["isolated_gateway"](release=True, track_sql=True) as (base, secret, pg, _):
        users = prepare(base, secret, pg)
        results = [run_stage(pg, users, level, max(options.cycles, math.ceil(128 / level)))
                   for level in options.levels]
        for client, _, _ in users:
            client.logout()
    print(json.dumps({"profile": "release", "accounts": ACCOUNTS, "task_rows": ACCOUNTS * TASKS_PER_ACCOUNT,
                      "warmup_cycles": 1, "workload": WORKLOAD, "stages": results}, indent=2))


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    main()
