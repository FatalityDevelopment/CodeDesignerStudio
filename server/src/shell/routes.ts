// Shell integration routes.
//
//   POST /api/open                {path}: open a file in the workbench tab used last ({delivered: false} when none)
//   GET  /api/associations        workspace extensions Windows opens with Studio
//   POST /api/associations        {associations: [{extension, description}]}: make it exactly these (opening
//                                 through this server's port)
//   WS   /api/workbench           a workbench tab: receives {type:'open', path}, sends {type:'focus'}
//   POST /api/ui/call             {tool, args}: runs one of the AI's UI tools in the tab focused last (mcp/studio.ts)

import type { IncomingMessage, ServerResponse } from 'node:http';
import { currentAssociations, setAssociations, type Association } from './associations.ts';
import { callWorkbench, deliverOpen } from './openRequests.ts';

function json(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json', 'Cache-Control': 'no-store' });
  res.end(JSON.stringify(body));
}

async function readJson(req: IncomingMessage): Promise<Record<string, unknown>> {
  let body = '';
  for await (const chunk of req) {
    body += chunk;
    if (body.length > 1 << 16) { throw new Error('Request too large'); }
  }
  return body ? JSON.parse(body) as Record<string, unknown> : {};
}

export async function handleShellRoutes(req: IncomingMessage, res: ServerResponse, url: URL, serverPort: number): Promise<boolean> {
  const route = `${req.method} ${url.pathname}`;
  try {
    switch (route) {
      case 'POST /api/open': {
        const { path } = await readJson(req);
        if (typeof path !== 'string' || !path) { json(res, 400, { error: 'Which file? {path}' }); return true; }
        json(res, 200, { delivered: deliverOpen(path) });
        return true;
      }
      case 'GET /api/associations':
        json(res, 200, { supported: process.platform === 'win32', extensions: await currentAssociations() });
        return true;
      case 'POST /api/associations': {
        const b = await readJson(req);
        const list = (Array.isArray(b.associations) ? b.associations : [])
          .filter((a): a is Association => !!a && typeof a.extension === 'string' && typeof a.description === 'string');
        json(res, 200, { supported: true, extensions: await setAssociations(list, serverPort === 5181 ? undefined : serverPort) });
        return true;
      }
      case 'POST /api/ui/call': {
        const b = await readJson(req);
        if (typeof b.tool !== 'string' || !/^[a-z_]{1,40}$/.test(b.tool)) { json(res, 400, { error: 'Which tool? {tool, args}' }); return true; }
        try { json(res, 200, { result: await callWorkbench(b.tool, b.args ?? {}) }); }
        catch (err) { json(res, 200, { error: (err as Error).message }); }
        return true;
      }
      default:
        return false;
    }
  } catch (err) {
    json(res, 400, { error: (err as Error).message });
    return true;
  }
}
