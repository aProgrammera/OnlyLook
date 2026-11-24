#!/usr/bin/env python3
"""Glance DB helper — 常驻进程，stdin/stdout JSON-lines 协议。

请求: {"id": n, "op": "query"|"close"|"cancel", "key": "...", "conn": {...}, "sql": "...", "limit": n}
响应: {"id": n, "ok": true, "columns": [...], "rows": [[...]], "elapsed_ms": n, "truncated": bool}
      {"id": n, "ok": false, "error": "..."}

查询在工作线程执行，主线程随时处理 cancel：MySQL 用独立连接 KILL QUERY，
Oracle 用 connection.cancel()。响应带请求 id，调用方按 id 匹配。
所有连接都是只读会话：即使上层守卫漏判，数据库本身也会拒绝写。
"""
import importlib
import json
import queue
import sys
import threading
import time

CONNS = {}
OUT = queue.Queue()
QUERY_TIMEOUT = 60


def load_driver(module):
    try:
        return importlib.import_module(module)
    except ImportError as exc:
        name = exc.name or module
        raise RuntimeError(
            f"缺少 Python 驱动 {name}（当前解释器 {sys.executable}）："
            f"请执行 {sys.executable} -m pip install {name}，"
            f"或用 GLANCE_PYTHON 指定装有该驱动的 python3"
        ) from exc


def do_connect(cfg):
    kind = cfg.get("kind")
    host = cfg.get("host") or "127.0.0.1"
    user = cfg.get("user", "")
    password = cfg.get("password", "")
    if kind == "mysql":
        pymysql = load_driver("pymysql")
        params = dict(
            host=host,
            port=int(cfg.get("port") or 3306),
            user=user,
            password=password,
            database=cfg.get("database") or None,
            charset="utf8mb4",
            connect_timeout=10,
            read_timeout=QUERY_TIMEOUT,
            write_timeout=QUERY_TIMEOUT,
            autocommit=True,
        )
        conn = pymysql.connect(**params)
        with conn.cursor() as cur:
            cur.execute("SET SESSION TRANSACTION READ ONLY")
        return {
            "conn": conn,
            "kind": kind,
            "params": params,
            "thread_id": conn.thread_id(),
        }
    if kind == "oracle":
        oracledb = load_driver("oracledb")
        service = cfg.get("service") or cfg.get("database")
        dsn = f"{host}:{int(cfg.get('port') or 1521)}/{service}"
        conn = oracledb.connect(
            user=user, password=password, dsn=dsn, tcp_connect_timeout=10
        )
        conn.autocommit = True
        conn.call_timeout = QUERY_TIMEOUT * 1000
        return {"conn": conn, "kind": kind}
    raise ValueError(f"不支持的数据库类型: {kind}")


def get_conn(key, cfg):
    entry = CONNS.get(key)
    if entry is not None:
        try:
            # 不自动重连：重连会丢掉只读会话设置，失败就整个重建。
            if entry["kind"] == "mysql":
                entry["conn"].ping(reconnect=False)
            else:
                entry["conn"].ping()
            return entry
        except Exception:
            try:
                entry["conn"].close()
            except Exception:
                pass
            CONNS.pop(key, None)
    entry = do_connect(cfg)
    CONNS[key] = entry
    return entry


def to_cell(value):
    if value is None or isinstance(value, (int, float, str, bool)):
        return value
    if isinstance(value, (bytes, bytearray, memoryview)):
        return f"<binary {len(value)}B>"
    return str(value)


def run_query(key, cfg, sql, limit):
    entry = get_conn(key, cfg)
    conn = entry["conn"]
    start = time.time()
    cur = conn.cursor()
    try:
        if entry["kind"] == "oracle":
            # Oracle 没有会话级只读，每个事务开头声明一次（autocommit 保证上个事务已结束）。
            cur.execute("SET TRANSACTION READ ONLY")
        cur.execute(sql)
        columns = [d[0] for d in cur.description] if cur.description else []
        rows = [list(map(to_cell, row)) for row in cur.fetchmany(limit + 1)]
        truncated = len(rows) > limit
        if truncated:
            rows = rows[:limit]
        return {
            "columns": columns,
            "rows": rows,
            "elapsed_ms": int((time.time() - start) * 1000),
            "truncated": truncated,
        }
    finally:
        cur.close()


def do_cancel(key):
    entry = CONNS.get(key)
    if entry is None:
        return
    if entry["kind"] == "mysql":
        pymysql = load_driver("pymysql")
        kill = pymysql.connect(**entry["params"])
        try:
            with kill.cursor() as cur:
                cur.execute(f"KILL QUERY {int(entry['thread_id'])}")
        finally:
            kill.close()
    else:
        entry["conn"].cancel()


def handle(req):
    op = req.get("op")
    if op == "query":
        key = req.get("key") or "default"
        out = run_query(key, req["conn"], req["sql"], int(req.get("limit") or 500))
        return {"ok": True, **out}
    if op == "close":
        entry = CONNS.pop(req.get("key"), None)
        if entry is not None:
            entry["conn"].close()
        return {"ok": True}
    return {"ok": False, "error": f"未知操作: {op}"}


def error_text(exc):
    return str(exc).split("\n")[0] or exc.__class__.__name__


def worker(req):
    try:
        resp = {"id": req.get("id"), **handle(req)}
    except Exception as e:
        resp = {"id": req.get("id"), "ok": False, "error": error_text(e)}
    OUT.put(resp)


def writer():
    while True:
        resp = OUT.get()
        sys.stdout.write(json.dumps(resp, ensure_ascii=False, default=str) + "\n")
        sys.stdout.flush()


def main():
    threading.Thread(target=writer, daemon=True).start()
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except Exception:
            continue
        if req.get("op") == "cancel":
            try:
                do_cancel(req.get("key"))
                resp = {"id": req.get("id"), "ok": True}
            except Exception as e:
                resp = {"id": req.get("id"), "ok": False, "error": error_text(e)}
            OUT.put(resp)
            continue
        threading.Thread(target=worker, args=(req,), daemon=True).start()


if __name__ == "__main__":
    main()
