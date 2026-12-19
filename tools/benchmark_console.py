"""Measure console requests on disposable services, checking every result.

Build aether-gateway first. This runner deliberately has no option to change
the gateway URL or supply an existing database. Output is JSON with timings
and counts only. Run on an otherwise idle machine for meaningful comparisons.
"""

import json
import runpy
import signal
import statistics
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.request import ProxyHandler, build_opener

console = runpy.run_path(str(Path(__file__).with_name("verify_console.py")))
MODELS = "/api/admin/models/global"
PROVIDERS = "/api/admin/providers/"


def measure(results, label, operation, validate, runs=5, warmup=1, prepare=None):
    samples = []
    for n in range(warmup + runs):
        if prepare:
            prepare()
        start = time.perf_counter()
        result = operation()
        elapsed = (time.perf_counter() - start) * 1000
        validate(result)
        if n >= warmup:
            samples.append(round(elapsed, 3))
    results[label] = {"median_ms": statistics.median(samples), "samples_ms": samples}


def health(client, results):
    client.request("PUT", "/api/admin/endpoints/health/v2/publication", {
        "enabled": True, "objects": [
            {"kind": "api_format", "value": f"private-{i}", "display_name": f"Object {i}",
             "public_id": f"published-{i}"} for i in range(60)
        ],
    })
    root = client.base + "/api/public/health/v2/"
    query = "?kind=api_format&window=6h&limit=25&offset=0"
    readers = [build_opener(ProxyHandler({})) for _ in range(2)]

    def fetch(resource):
        with readers[int(resource.startswith("summary"))].open(root + resource, timeout=10) as response:
            data = response.read()
        assert b"private-" not in data
        return json.loads(data)["data"], len(data)

    timings = {"paired": [], "merged": []}
    sizes = {key: [] for key in timings}
    with ThreadPoolExecutor(max_workers=2) as pool:
        for i in range(67):
            for label in (["paired", "merged"] if i % 2 else ["merged", "paired"]):
                start = time.perf_counter()
                if label == "paired":
                    (page, size), (summary, extra) = pool.map(fetch, ["objects" + query, "summary" + query])
                    size += extra
                    separate = page, summary
                else:
                    page, size = fetch("objects" + query + "&include_summary=true")
                    combined = page, page.pop("summary")
                elapsed = (time.perf_counter() - start) * 1000
                if i >= 7:
                    timings[label].append(round(elapsed, 3))
                    sizes[label].append(size)
            assert separate == combined
            assert len(page["items"]) == 25 and page["total"] == 60 and separate[1]["object_count"] == 60
    for label, ms in timings.items():
        results["health_" + label] = {
            "median_ms": round(statistics.median(ms), 3), "rounds": len(ms),
            "p95_ms": round(statistics.quantiles(ms, n=20, method="inclusive")[-1], 3),
            "mean_bytes": round(statistics.mean(sizes[label])),
        }


def default_group(client, seed, results):
    groups = "/api/admin/user-groups"
    target, other = [client.post(groups, {"name": name}, (200, 201))["id"] for name in ("Target", "Existing")]
    seed(f"""
        INSERT INTO users (id, username, email_verified)
        SELECT 'sample-'||x, 'sample'||x, false FROM generate_series(1,1000) x;
        INSERT INTO user_group_members (group_id, user_id)
        SELECT '{other}', 'sample-'||x FROM generate_series(501,1000) x;
    """)

    def validate(result):
        assert result["default_group_id"] == target
        members = client.get(groups + "/" + target + "/members")["items"]
        assert {m["user_id"] for m in members} == {f"sample-{i}" for i in range(1, 501)}

    measure(results, "assign_500_users", lambda: client.request("PUT", groups + "/default", {"group_id": target}),
            validate, prepare=lambda: seed(f"DELETE FROM user_group_members WHERE group_id='{target}'"))


def database_query(pg, statement):
    return console["docker"]("exec", "-i", pg, "psql", "-tAX", "-v", "ON_ERROR_STOP=1",
                             "-U", "postgres", "-d", "aether_test", data=statement)


def catalog_operations(client, pg, results):
    provider = client.post(PROVIDERS, {
        "name": "Catalog import", "provider_type": "custom", "is_active": False,
    }, (200, 201))["id"]
    names = [f"catalog-bench-{i}" for i in range(100)]
    path = PROVIDERS + provider + "/import-from-upstream"

    def sql(statement):
        return database_query(pg, statement)

    sql("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")

    def prepare():
        sql("""
            DELETE FROM models WHERE provider_model_name LIKE 'catalog-bench-%';
            DELETE FROM global_models WHERE name LIKE 'catalog-bench-%';
            SELECT pg_stat_statements_reset();
        """)

    def validate_import(response):
        assert not response["errors"]
        assert [r["model_id"] for r in response["success"]] == names
        assert all(r["created_global_model"] for r in response["success"])

    def count_catalog_queries():
        return int(sql("""
            SELECT COALESCE(SUM(calls),0)::bigint FROM pg_stat_statements
            WHERE query ~* '\\m(FROM|JOIN|INTO)\\s+(global_models|models)\\M'
              AND query NOT ILIKE '%pg_stat_statements%'
        """))

    measure(results, "import_100_models", lambda: client.post(path, {"model_ids": names, "price_per_request": 0.1}),
            validate_import, prepare=prepare)
    results["import_100_models"]["model_statements"] = count_catalog_queries()

    def validate_catalog(response):
        entries = {r["global_model_name"]: r["providers"] for r in response["models"]}
        assert len(entries) == response["total"]
        for name in names:
            assert len(entries[name]) == 1 and entries[name][0]["provider_id"] == provider
            assert entries[name][0]["target_model"] == name and entries[name][0]["price_per_request"] == 0.1

    measure(results, "catalog_100_models", lambda: client.get("/api/admin/models/catalog"),
            validate_catalog, prepare=lambda: sql("SELECT pg_stat_statements_reset()"))
    results["catalog_100_models"]["model_statements"] = count_catalog_queries()
    global_ids = {r["name"]: r["id"] for r in client.get(MODELS + "?limit=1000")["models"]}
    batch = [{"global_model_id": global_ids[name], "provider_model_name": "raw-" + name,
              "price_per_request": 0.25, "supports_streaming": True} for name in names]

    def clear_batch():
        sql("""
            DELETE FROM models WHERE provider_model_name LIKE 'raw-catalog-bench-%';
            SELECT pg_stat_statements_reset();
        """)

    def validate_batch(rows):
        assert [{k: row[k] for k in batch[0]} for row in rows] == batch

    measure(results, "create_100_links", lambda: client.post(PROVIDERS + provider + "/models/batch", batch),
            validate_batch, prepare=clear_batch)
    results["create_100_links"]["model_statements"] = count_catalog_queries()
    clear_batch()
    prepare()
    client.request("DELETE", PROVIDERS + provider, expect=(200, 202, 204))


def picker_reads(client, pg, results):
    """Compare equal pages using raw body bytes and catalog SELECTs, excluding login and background writes."""
    database_query(pg, "CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
    for kind, url, field, fields in (
        ("provider", PROVIDERS + "summary?page_size=1000", "items", {"id", "name", "is_active"}),
        ("model", MODELS + "?limit=1000", "models", {"id", "name", "display_name", "is_active"}),
    ):
        original = client.get(url)[field]
        assert len(original) == 100
        expected = [{k: r[k] for k in fields} for r in original]
        for view in ("full", "options"):
            path = url + ("&view=options" if view == "options" else "")
            label = f"{kind}_{view}_100"
            sizes = []

            def validate(result):
                rows = result[field]
                assert result["total"] == 100 and result["pagination"]["has_more"] is False
                assert [{k: r[k] for k in fields} for r in rows] == expected
                if view == "options":
                    assert rows == expected
                sizes.append(client.last_body_bytes)

            measure(results, label, lambda: client.get(path), validate)
            results[label]["body_bytes"] = statistics.median(sizes[1:])
            if view == "options":
                assert results[label]["body_bytes"] < results[f"{kind}_full_100"]["body_bytes"]
            if kind == "provider":
                database_query(pg, "SELECT pg_stat_statements_reset()")
                validate(client.get(path))
                count = database_query(pg, """
                    SELECT COALESCE(SUM(calls),0)::bigint FROM pg_stat_statements
                    WHERE query ~* '^\\s*(SELECT|WITH)\\s'
                      AND query ~* '\\m(FROM|JOIN)\\s+(providers|provider_endpoints|provider_api_keys|models)\\M'
                      AND query NOT ILIKE '%pg_stat_statements%'
                """)
                results[label]["catalog_selects"] = int(count)
        if kind == "provider":
            # The provider list itself is cached. A warm picker issues zero
            # catalog queries, a cold picker reads only the provider list.
            assert results["provider_options_100"]["catalog_selects"] <= 1
            assert results["provider_full_100"]["catalog_selects"] >= 2


def key_deletion(client, pg, results):
    """Time the HTTP request alone. Only report aggregates from this disposable database."""
    provider = client.post(PROVIDERS, {
        "name": "Deletion fixture", "is_active": False, "provider_type": "custom",
    }, (200, 201))["id"]
    ids = [f"benchmark-key-{i}" for i in range(1, 101)]
    path = "/api/admin/endpoints/keys/batch-delete"

    def sql(statement):
        return database_query(pg, statement)

    sql("CREATE EXTENSION IF NOT EXISTS pg_stat_statements")
    counts = []

    def prepare():
        sql(f"""
            INSERT INTO provider_api_keys (id, name, provider_id, total_tokens, total_cost_usd, is_active, created_at, updated_at)
            SELECT 'benchmark-key-'||i, 'Test key '||i, '{provider}', 0, 0, FALSE, NOW(), NOW()
            FROM generate_series(1,100) i;
            INSERT INTO pool_member_scores (id, pool_kind, pool_id, member_kind, member_id,
                                            capability, scope_kind, score_reason, updated_at)
            SELECT 'benchmark-score-'||i, 'provider_key_pool', '{provider}', 'provider_api_key',
                   'benchmark-key-'||i, 'account', 'account', '{{}}'::jsonb, 1 FROM generate_series(1,100) i;
            SELECT pg_stat_statements_reset();
        """)

    def validate(result):
        assert result["success_count"] == 100 and result["failed_count"] == 0 and not result["failed"]
        queries = sql("""
            SELECT COALESCE(SUM(calls),0)::bigint FROM pg_stat_statements
            WHERE (query ILIKE '%DELETE FROM provider_api_keys%' OR query ILIKE '%DELETE FROM pool_member_scores%')
              AND query NOT ILIKE '%pg_stat_statements%'
        """)
        assert int(queries) > 0
        counts.append(int(queries))
        assert sql(f"SELECT COUNT(*) FROM provider_api_keys WHERE provider_id='{provider}'") == "0"
        assert sql(f"SELECT COUNT(*) FROM pool_member_scores WHERE pool_id='{provider}'") == "0"

    measure(results, "delete_100_keys", lambda: client.post(path, {"ids": ids}), validate, prepare=prepare)
    results["delete_100_keys"]["delete_statements"] = counts[1:]
    assert max(counts) <= 2, "Key removal should delete keys and pool scores in two statements"


def model_batches(client, seed, results):
    ids = [f"sample-gm-{i}" for i in range(1, 101)]

    def validate_delete(result):
        assert result["success_count"] == 100 and not result["failed"]
        assert client.get(MODELS)["total"] == 0

    measure(results, "delete_100_models", lambda: client.post(MODELS + "/batch-delete", {"ids": ids}),
            validate_delete, prepare=lambda: seed("""
                INSERT INTO global_models (id,name,display_name,is_active,usage_count,created_at,updated_at)
                SELECT 'sample-gm-'||i,'S-'||i,'sample-'||i,TRUE,0,NOW(),NOW() FROM generate_series(1,100) i
            """))
    models = [client.post(MODELS, {"name": f"mg-{i}", "display_name": f"Model {i}"}, (200, 201))["id"]
              for i in range(100)]
    providers = [client.post(PROVIDERS, {"name": f"Provider {i}", "is_active": False, "provider_type": "custom"},
                             (200, 201))["id"] for i in range(100)]

    def assignment(name, path, body, field, expected):
        def validate(result):
            assert not result["errors"] and [r[field] for r in result["success"]] == expected
            assert all(r["provider_model_id"] for r in result["success"])

        measure(results, name, lambda: client.post(path, body), validate,
                prepare=lambda: seed("DELETE FROM models WHERE provider_model_name LIKE 'mg-%'"))

    assignment("assign_100_models", PROVIDERS + providers[0] + "/assign-global-models",
               {"global_model_ids": models}, "global_model_id", models)
    assignment("assign_100_providers", MODELS + "/" + models[0] + "/assign-to-providers",
               {"provider_ids": providers, "create_models": True}, "provider_id", providers)
    return models, providers


def remove_mappings(client, results, model, providers):
    """One global model linked to 100 providers, as in the model editor."""
    items = []

    def prepare():
        assigned = client.post(MODELS + "/" + model + "/assign-to-providers",
                               {"provider_ids": providers, "create_models": True})
        assert not assigned["errors"] and len(assigned["success"]) == len(providers)
        items[:] = [{"provider_id": r["provider_id"], "model_id": r["provider_model_id"]}
                    for r in assigned["success"]]

    def validate(result):
        assert result["success_count"] == len(items) and not result["failed"]
        assert client.get(MODELS + "/" + model)["id"] == model

    measure(results, "unlink_100_provider_models",
            lambda: client.post("/api/admin/provider-models/batch-delete", {"items": items}),
            validate, prepare=prepare)


def exports_and_balances(client, results, models, providers):
    extra = client.post(MODELS + "/" + models[1] + "/assign-to-providers",
                        {"provider_ids": providers[:50], "create_models": True})
    assert len(extra["success"]) == 50

    def validate_export(result):
        rows = result.get("config_data", result)["providers"]
        assert len(rows) == 100
        for row in rows:
            expected = {"mg-0", "mg-1"} if int(row["name"].split()[1]) < 50 else {"mg-0"}
            assert {model["global_model_name"] for model in row["models"]} == expected

    for kind in ("config", "data"):
        path = "/api/admin/system/" + kind + "/export"
        measure(results, kind + "_export", lambda url=path: client.get(url), validate_export, runs=11, warmup=2)
    for pid in providers:
        client.post("/api/admin/endpoints/providers/" + pid + "/endpoints",
                    {"provider_id": pid, "api_format": "openai:chat", "base_url": "https://example.test",
                     "is_active": False}, (200, 201))

    def validate_balances(result):
        assert set(result) == set(providers)
        assert all(r["status"] == "not_configured" and r["action_type"] == "query_balance"
                   for r in result.values())

    measure(results, "balance_100_unconfigured", lambda: client.post("/api/admin/provider-ops/batch/balance", providers),
            validate_balances, runs=31, warmup=3)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("Run without -O to keep response checks enabled.")
    signal.signal(signal.SIGTERM, signal.default_int_handler)
    measurements = {}
    with console["isolated_gateway"](track_sql=True) as (base, password, pg, _redis):
        admin = console["Client"](base)
        admin.login(console["ADMIN"], password)
        checks = console["ConsoleChecks"]()
        checks.pg = pg
        health(admin, measurements)
        catalog_operations(admin, pg, measurements)
        for operation, maximum in (("import_100_models", 3), ("catalog_100_models", 3),
                                   ("create_100_links", 4)):
            statements = measurements[operation]["model_statements"]
            assert 0 < statements <= maximum, (operation, statements, maximum)
        models, providers = model_batches(admin, checks.seed_database, measurements)
        exports_and_balances(admin, measurements, models, providers)
        picker_reads(admin, pg, measurements)
        remove_mappings(admin, measurements, models[2], providers)
        default_group(admin, checks.seed_database, measurements)
        key_deletion(admin, pg, measurements)
        admin.logout()
    print(json.dumps(measurements, indent=2))
