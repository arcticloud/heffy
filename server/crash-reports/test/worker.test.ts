import test from "node:test";
import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { DatabaseSync } from "node:sqlite";

import { handleFetch, handleScheduled, type D1Database, type Env } from "../src/index.ts";

const SCHEMA = readFileSync(new URL("../schema.sql", import.meta.url), "utf8");

type Row = Record<string, unknown>;

class TestStatement {
  private readonly db: TestD1;
  private readonly sql: string;
  private params: unknown[] = [];

  constructor(db: TestD1, sql: string) {
    this.db = db;
    this.sql = sql;
  }

  bind(...params: unknown[]): TestStatement {
    this.params = params;
    return this;
  }

  async run(): Promise<{ success: boolean; meta: { changes: number } }> {
    if (this.db.writeGate) {
      await this.db.writeGate;
    }
    if (this.db.failInsert && /^INSERT\b/i.test(this.sql.trim())) {
      throw new Error("D1 write failed");
    }
    const result = this.db.database.prepare(this.sql).run(...(this.params as never[]));
    return { success: true, meta: { changes: Number(result.changes) } };
  }
}

class TestD1 implements D1Database {
  readonly database = new DatabaseSync(":memory:");
  writeGate?: Promise<void>;
  failInsert = false;

  constructor() {
    this.database.exec(SCHEMA);
  }

  prepare(sql: string) {
    return new TestStatement(this, sql);
  }

  rows(): Row[] {
    return this.database
      .prepare(
        "SELECT id, report_id, app_version, os_build, arch, error_code, stack, received_at FROM crash ORDER BY id",
      )
      .all() as Row[];
  }
}

function envWith(db: TestD1): Env {
  return { DB: db };
}

function validReport() {
  return {
    app_version: "0.2.4",
    os_build: "Windows 11 23H2 build 22631",
    arch: "x86_64",
    error_code: "brain_start_failed",
    stack: "at start (brain.ts:10:4)",
    report_id: randomUUID(),
  };
}

function crashRequest(body: unknown, headers: Record<string, string> = {}): Request {
  return new Request("https://crash.heffy.dev/v1/crash", {
    method: "POST",
    headers: { "content-type": "application/json", ...headers },
    body: JSON.stringify(body),
  });
}

test("valid report is accepted and stored without the client IP", async () => {
  const db = new TestD1();
  const report = validReport();
  const response = await handleFetch(
    crashRequest(report, { "cf-connecting-ip": "203.0.113.9" }),
    envWith(db),
  );

  assert.equal(response.status, 202);
  const rows = db.rows();
  assert.equal(rows.length, 1);
  assert.equal(rows[0].report_id, report.report_id);
  assert.equal(rows[0].app_version, report.app_version);
  assert.equal(rows[0].os_build, report.os_build);
  assert.equal(rows[0].arch, report.arch);
  assert.equal(rows[0].error_code, report.error_code);
  assert.equal(rows[0].stack, report.stack);
  assert.equal(rows[0].received_at != null, true);
  assert.equal("ip" in rows[0], false);
  assert.equal(JSON.stringify(rows[0]).includes("203.0.113.9"), false);
});

test("unknown field returns 400", async () => {
  const db = new TestD1();
  const response = await handleFetch(
    crashRequest({ ...validReport(), screen_text: "secret" }),
    envWith(db),
  );

  assert.equal(response.status, 400);
  assert.equal(db.rows().length, 0);
});

test("wrong content type returns 415", async () => {
  const db = new TestD1();
  const response = await handleFetch(
    crashRequest(validReport(), { "content-type": "text/plain" }),
    envWith(db),
  );

  assert.equal(response.status, 415);
  assert.equal(db.rows().length, 0);
});

test("invalid report_id returns 400 at the Worker boundary", async () => {
  const db = new TestD1();
  const invalidIds = [
    "",
    "not-a-uuid",
    "11111111-1111-4111-8111-11111111111z",
    "00000000-0000-0000-0000-000000000000",
    "11111111-1111-1111-8111-111111111111",
    "11111111-1111-4111-1111-111111111111",
    "11111111-1111-4111-c111-111111111111",
  ];
  for (const report_id of invalidIds) {
    const response = await handleFetch(crashRequest({ ...validReport(), report_id }), envWith(db));
    assert.equal(response.status, 400, report_id);
  }
  assert.equal(db.rows().length, 0);
});

test("plaintext HTTP is rejected before reading the body and writes nothing", async () => {
  const db = new TestD1();
  const request = new Request("http://crash.heffy.dev/v1/crash", {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(validReport()),
  });
  assert.equal(request.bodyUsed, false);
  const response = await handleFetch(request, envWith(db));

  assert.equal(response.status, 400);
  assert.deepEqual(await response.json(), { error: "https_required" });
  assert.equal(request.bodyUsed, false);
  assert.equal(db.rows().length, 0);
});

test("body over 64 KB returns 413", async () => {
  const db = new TestD1();
  const report = validReport();
  report.stack = "a".repeat(65 * 1024);
  const body = JSON.stringify(report);
  assert.ok(Buffer.byteLength(body, "utf8") > 64 * 1024);
  const response = await handleFetch(crashRequest(report), envWith(db));

  assert.equal(response.status, 413);
  assert.equal(db.rows().length, 0);
});

test("oversized streamed body returns 413 and stops reading early", async () => {
  const db = new TestD1();
  let pulls = 0;
  let cancelled = false;
  const chunk = new Uint8Array(32 * 1024).fill(0x20);
  const stream = new ReadableStream<Uint8Array>({
    pull(controller) {
      if (pulls >= 5) {
        controller.close();
        return;
      }
      pulls += 1;
      controller.enqueue(chunk);
    },
    cancel() {
      cancelled = true;
    },
  });
  const init = {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: stream,
    duplex: "half",
  } as RequestInit;
  const request = new Request("https://crash.heffy.dev/v1/crash", init);

  assert.equal(request.headers.get("content-length"), null);
  const response = await handleFetch(request, envWith(db));

  assert.equal(response.status, 413);
  assert.equal(db.rows().length, 0);
  assert.equal(pulls, 3);
  assert.equal(cancelled, true);
});

test("same report_id is rate limited across letter case and stored in lowercase", async () => {
  const db = new TestD1();
  const report_id = randomUUID();
  const first = await handleFetch(
    crashRequest({ ...validReport(), report_id: report_id.toUpperCase() }),
    envWith(db),
  );
  const second = await handleFetch(
    crashRequest({ ...validReport(), report_id: report_id.toLowerCase() }),
    envWith(db),
  );

  assert.equal(first.status, 202);
  assert.equal(second.status, 429);
  const rows = db.rows();
  assert.equal(rows.length, 1);
  assert.equal(rows[0].report_id, report_id.toLowerCase());
});

test("concurrent duplicates store one row and the other request gets 429", async () => {
  const db = new TestD1();
  let release: () => void = () => {};
  db.writeGate = new Promise<void>((resolve) => {
    release = resolve;
  });
  const report = validReport();
  const first = handleFetch(crashRequest(report), envWith(db));
  const second = handleFetch(crashRequest(report), envWith(db));

  await new Promise<void>((resolve) => setImmediate(resolve));
  release();
  const responses = await Promise.all([first, second]);

  assert.deepEqual(responses.map((response) => response.status).sort(), [202, 429]);
  assert.equal(db.rows().length, 1);
});

test("D1 write failure returns 500 storage_error", async () => {
  const db = new TestD1();
  db.failInsert = true;
  const response = await handleFetch(crashRequest(validReport()), envWith(db));

  assert.equal(response.status, 500);
  assert.deepEqual(await response.json(), { error: "storage_error" });
  assert.equal(db.rows().length, 0);
});

test("scheduled cleanup deletes expired rows and keeps recent rows in the real schema", async () => {
  const db = new TestD1();
  const insert = db.database.prepare(
    "INSERT INTO crash (report_id, app_version, os_build, arch, error_code, stack, received_at) " +
      "VALUES (?, ?, ?, ?, ?, ?, datetime('now', ?))",
  );
  insert.run(
    "11111111-1111-4111-8111-111111111111",
    "0.2.4",
    "Windows 11",
    "x86_64",
    "expired",
    "stack",
    "-91 days",
  );
  insert.run(
    "22222222-2222-4222-8222-222222222222",
    "0.2.4",
    "Windows 11",
    "x86_64",
    "recent",
    "stack",
    "-89 days",
  );

  await handleScheduled(envWith(db));

  const rows = db.rows();
  assert.equal(rows.length, 1);
  assert.equal(rows[0].error_code, "recent");
});
