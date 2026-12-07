// Calls to the Tasket server. Only the service worker imports this: it holds the token.

import type { ApiError } from "@/api/ApiError";
import type { PairReply } from "@/api/PairReply";
import type { PairRequest } from "@/api/PairRequest";

export interface Connection {
  port: number;
  token: string;
}

export async function call<T>(
  connection: Connection,
  method: "GET" | "POST" | "PATCH",
  path: string,
  body?: unknown,
): Promise<T> {
  const headers: Record<string, string> = { Authorization: `Bearer ${connection.token}` };
  let payload: BodyInit | undefined;
  if (body instanceof Blob) {
    headers["Content-Type"] = body.type;
    payload = body;
  } else if (body !== undefined) {
    headers["Content-Type"] = "application/json";
    payload = JSON.stringify(body);
  }
  const response = await send(connection.port, path, { method, headers, body: payload });
  return (await response.json()) as T;
}

/** Trades the code `tasket pair` shows for a token of the extension's own. */
export async function pair(port: number, code: string): Promise<Connection> {
  const request: PairRequest = { code };
  const response = await send(port, "/pair", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(request),
  });
  const reply = (await response.json()) as PairReply;
  return { port, token: reply.token };
}

async function send(port: number, path: string, init: RequestInit): Promise<Response> {
  let response: Response;
  try {
    response = await fetch(`http://127.0.0.1:${port}${path}`, init);
  } catch {
    throw new Error(`Tasket is not running on port ${port}. Start it with \`tasket serve\`.`);
  }
  if (!response.ok) {
    const failure = (await response.json().catch(() => null)) as ApiError | null;
    throw new Error(failure?.error ?? `Tasket answered ${response.status}.`);
  }
  return response;
}
