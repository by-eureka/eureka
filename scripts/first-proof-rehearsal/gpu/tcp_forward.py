#!/usr/bin/env python3
"""TCP forwarder: LISTEN_HOST:LISTEN_PORT -> 127.0.0.1:UPSTREAM_PORT, for peers in ALLOW only.
The SGLang server behind it still checks its own API key on every request."""
import asyncio, sys
LH, LP, RP = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
ALLOW = set(sys.argv[4].split(','))
async def pipe(r, w):
    try:
        while True:
            d = await r.read(65536)
            if not d:
                break
            w.write(d)
            await w.drain()
    except Exception:
        pass
    finally:
        try:
            w.close()
        except Exception:
            pass
async def handle(cr, cw):
    peer = (cw.get_extra_info('peername') or ('',))[0]
    if peer not in ALLOW:
        cw.close()
        return
    try:
        ur, uw = await asyncio.open_connection('127.0.0.1', RP)
    except Exception:
        cw.close()
        return
    await asyncio.gather(pipe(cr, uw), pipe(ur, cw))
async def main():
    srv = await asyncio.start_server(handle, LH, LP)
    async with srv:
        await srv.serve_forever()
asyncio.run(main())
