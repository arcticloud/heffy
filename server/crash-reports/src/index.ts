// Heffy crash report endpoint, deployed as a Cloudflare Worker with D1.

export interface D1Result {
  success?: boolean;
  meta?: { changes?: number };
}

export interface D1PreparedStatement {
  bind(...values: unknown[]): D1PreparedStatement;
  run(): Promise<D1Result>;
}

export interface D1Database {
  prepare(query: string): D1PreparedStatement;
}

export interface Env {
  DB: D1Database;
}

export const MAX_BODY_BYTES = 64 * 1024;
export const RETENTION_DAYS = 90;
export const FIELDS = [
  "app_version",
  "os_build",
  "arch",
  "error_code",
  "stack",
  "report_id",
] as const;

type FieldName = (typeof FIELDS)[number];
type CrashReport = Record<FieldName, string>;

const UUID_V4_RE =
  /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/i;

function reply(status: number, body: Record<string, string>): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json; charset=utf-8" },
  });
}

function isCrashReport(value: unknown): value is CrashReport {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    return false;
  }
  const obj = value as Record<string, unknown>;
  const keys = Object.keys(obj);
  if (keys.length !== FIELDS.length) {
    return false;
  }
  for (const field of FIELDS) {
    if (!Object.prototype.hasOwnProperty.call(obj, field) || typeof obj[field] !== "string") {
      return false;
    }
  }
  return UUID_V4_RE.test(obj.report_id as string);
}

type BodyRead =
  | { ok: true; bytes: Uint8Array }
  | { ok: false; reason: "too_large" | "bad_body" };

async function readBodyLimited(request: Request, limit: number): Promise<BodyRead> {
  if (!request.body) {
    return { ok: true, bytes: new Uint8Array(0) };
  }
  const reader = request.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) {
        break;
      }
      if (value) {
        total += value.byteLength;
        if (total > limit) {
          try {
            await reader.cancel();
          } catch {
            // The oversized body is rejected either way.
          }
          return { ok: false, reason: "too_large" };
        }
        chunks.push(value);
      }
    }
  } catch {
    return { ok: false, reason: "bad_body" };
  } finally {
    reader.releaseLock();
  }
  const bytes = new Uint8Array(total);
  let offset = 0;
  for (const chunk of chunks) {
    bytes.set(chunk, offset);
    offset += chunk.byteLength;
  }
  return { ok: true, bytes };
}

export async function handleFetch(request: Request, env: Env): Promise<Response> {
  const url = new URL(request.url);
  if (url.protocol !== "https:") {
    return reply(400, { error: "https_required" });
  }
  if (url.pathname !== "/v1/crash") {
    return reply(404, { error: "not_found" });
  }
  if (request.method !== "POST") {
    return reply(405, { error: "method_not_allowed" });
  }

  const contentType = (request.headers.get("content-type") ?? "").split(";")[0].trim().toLowerCase();
  if (contentType !== "application/json") {
    return reply(415, { error: "unsupported_media_type" });
  }

  const declaredLength = request.headers.get("content-length");
  if (declaredLength !== null) {
    const declared = Number(declaredLength);
    if (Number.isFinite(declared) && declared > MAX_BODY_BYTES) {
      return reply(413, { error: "body_too_large" });
    }
  }

  const body = await readBodyLimited(request, MAX_BODY_BYTES);
  if (!body.ok) {
    if (body.reason === "too_large") {
      return reply(413, { error: "body_too_large" });
    }
    return reply(400, { error: "bad_body" });
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(body.bytes));
  } catch {
    return reply(400, { error: "invalid_json" });
  }
  if (!isCrashReport(parsed)) {
    return reply(400, { error: "invalid_report" });
  }
  const report: CrashReport = { ...parsed, report_id: parsed.report_id.toLowerCase() };

  let result: D1Result;
  try {
    result = await env.DB.prepare(
      "INSERT INTO crash (report_id, app_version, os_build, arch, error_code, stack) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(report_id) DO NOTHING",
    )
      .bind(
        report.report_id,
        report.app_version,
        report.os_build,
        report.arch,
        report.error_code,
        report.stack,
      )
      .run();
  } catch {
    return reply(500, { error: "storage_error" });
  }
  if (result.success === false) {
    return reply(500, { error: "storage_error" });
  }
  if (result.meta?.changes === 0) {
    return reply(429, { error: "rate_limited" });
  }

  return reply(202, { status: "accepted" });
}

export async function handleScheduled(env: Env): Promise<void> {
  await env.DB.prepare("DELETE FROM crash WHERE received_at < datetime('now', ?)")
    .bind(`-${RETENTION_DAYS} days`)
    .run();
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    return handleFetch(request, env);
  },
  async scheduled(_event: unknown, env: Env, _ctx?: unknown): Promise<void> {
    await handleScheduled(env);
  },
};
