#!/usr/bin/env python3
import asyncio
import contextlib
import json
import logging
import os
import signal
from functools import wraps

log = logging.getLogger(__name__)
HOST, PORT = os.environ.get("HOST", "127.0.0.1"), int(os.environ.get("PORT", 8080))
ROUTES = {}


def route(path, *methods):
    def register(handler):
        for method in methods or ("GET",):
            ROUTES[method, path] = handler

        @wraps(handler)
        async def wrapper(*args, **kwargs):
            return await handler(*args, **kwargs)

        return wrapper

    return register


@route("/health")
async def health(_request):
    return 200, {"ok": True}


@route("/jobs", "GET", "POST")
async def jobs(request):
    match request:
        case {"method": "POST", "body": {"name": str(name), **rest}} if name:
            await request["queue"].put((name, rest))
            return 202, {"queued": name}
        case {"method": "GET"}:
            return 200, {"size": request["queue"].qsize()}
        case _:
            return 400, {"error": "bad request"}


async def read_request(reader):
    line = await asyncio.wait_for(reader.readline(), timeout=5)
    method, target, *_ = line.decode("ascii").split()
    headers = {}
    while (line := await reader.readline()) not in (b"\r\n", b"\n", b""):
        key, _, value = line.decode().partition(":")
        headers[key.strip().lower()] = value.strip()
    length = int(headers.get("content-length", 0))
    body = json.loads(await reader.readexactly(length)) if length > 0 else None
    return dict(method=method, path=target.split("?")[0], headers=headers, body=body)


async def handle(reader, writer, *, queue):
    try:
        request = await read_request(reader)
        handler = ROUTES.get((request["method"], request["path"]))
        if handler is None:
            status, payload = 404, {}
        else:
            status, payload = await handler(request | {"queue": queue})
    except (asyncio.TimeoutError, json.JSONDecodeError):
        status, payload = 400, {}
    except Exception:
        log.exception("unhandled error")
        status, payload = 500, {}
    finally:
        with contextlib.suppress(ConnectionError):
            data = json.dumps(payload).encode()
            writer.write(
                b"HTTP/1.1 %d\r\n" % status
                + b"Content-Length: %d\r\n\r\n" % len(data)
                + data
            )
            await writer.drain()
        writer.close()


async def worker(queue, name="worker"):
    while True:
        job, options = await queue.get()
        delay = options.get("delay", 0.1) ** 2
        log.info("%s: %s in %.1f", name, job, delay)
        await asyncio.sleep(delay)
        queue.task_done()


async def main():
    queue = asyncio.Queue(maxsize=100)
    stop = asyncio.Event()
    loop = asyncio.get_running_loop()
    for number in signal.SIGINT, signal.SIGTERM:
        loop.add_signal_handler(number, stop.set)

    server = await asyncio.start_server(
        lambda r, w: handle(r, w, queue=queue), HOST, PORT
    )
    async with server, asyncio.TaskGroup() as group:
        tasks = [group.create_task(worker(queue, f"w{i}")) for i in range(3)]
        await stop.wait()
        for task in tasks:
            task.cancel()
    remaining = [job async for job in drain(queue)]
    assert not remaining, f"{len(remaining)} jobs left"


async def drain(queue):
    while not queue.empty():
        yield queue.get_nowait()


if __name__ == "__main__":
    try:
        asyncio.run(main())
    except KeyboardInterrupt:
        pass
