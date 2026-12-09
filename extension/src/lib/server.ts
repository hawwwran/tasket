// Calls to the Tasket server. Only the service worker imports this: it holds the token.

import type { ApiError } from "@/api/ApiError";
import type { Inbox } from "@/api/Inbox";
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

/**
 * What waits for the user, on a page or anywhere. The extension updates apart from the
 * server, and a server from before the inbox (0.1.1) answers 404: nothing waits there.
 */
export async function inbox(connection: Connection, page?: string): Promise<Inbox> {
  const query = page === undefined ? "" : `?page=${encodeURIComponent(page)}`;
  try {
    return await call<Inbox>(connection, "GET", `/inbox${query}`);
  } catch (error) {
    if (isMissing(error)) return { questions: [], unseen: [] };
    throw error;
  }
}

/**
 * An attachment's bytes as a data URL, for a page of the extension to show as an image or
 * to hand to the user as a file.
 */
export async function image(connection: Connection, id: number): Promise<string> {
  const headers = { Authorization: `Bearer ${connection.token}` };
  const response = await send(connection.port, `/attachments/${id}`, { method: "GET", headers });
  const blob = await response.blob();
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let binary = "";
  // In pieces: a call takes only so many arguments.
  for (let at = 0; at < bytes.length; at += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  }
  return `data:${blob.type};base64,${btoa(binary)}`;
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
    throw new Refused(failure?.error ?? `Tasket answered ${response.status}.`, response.status);
  }
  return response;
}

/** Whether the server answered that what was asked for is not there, as a deleted task. */
export function isMissing(error: unknown): boolean {
  return error instanceof Refused && error.status === 404;
}

/** The server answered, and not with what was asked for. */
class Refused extends Error {
  constructor(
    message: string,
    readonly status: number,
  ) {
    super(message);
  }
}
