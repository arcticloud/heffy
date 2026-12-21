# Heffy crash report server

This folder holds the Cloudflare Worker that receives anonymous crash reports from Heffy. Reports are sent only after the user turns crash reports on in the app. The worker accepts one endpoint, stores each report in Cloudflare D1, and deletes rows older than 90 days.

## Endpoint and CRASH_HOST

Canonical endpoint: `https://REPLACE_WITH_WORKER_HOSTNAME/v1/crash`

The client task takes `CRASH_HOST` from this README:

`CRASH_HOST=REPLACE_WITH_WORKER_HOSTNAME`

`CRASH_HOST` is the hostname only, with no scheme and no path. After `npx wrangler@4 deploy` prints the deployed hostname, or after a custom domain is attached, the deployer must replace `REPLACE_WITH_WORKER_HOSTNAME` in both lines above with the final hostname and record the final `CRASH_HOST` value in the integration deployment notes for the L8 client task.

## What the endpoint accepts

`POST /v1/crash` on the canonical HTTPS endpoint with `Content-Type: application/json` and a body no larger than 64 KB. Plain HTTP requests are rejected with `400` `https_required` before the body is read. The JSON object must have exactly these six string fields:

- `app_version`: the Heffy version.
- `os_build`: the Windows build string.
- `arch`: the processor architecture.
- `error_code`: a short code for the failure.
- `stack`: the error stack, already redacted by the app.
- `report_id`: a random UUIDv4 made by the app. The worker validates the UUIDv4 version and variant nibbles, and stores the UUID in lowercase so the same ID in either letter case counts as one report.

The worker rejects unknown fields, extra or missing fields, a wrong content type, a non-UUIDv4 report id, and a body larger than 64 KB. It returns `202` when the report is stored. It returns `429` when the same `report_id` was already stored, which rate-limits repeats per report. The insert is a single `INSERT ... ON CONFLICT(report_id) DO NOTHING`, so concurrent duplicates store one row and the loser gets `429`. The worker never stores the client IP address in D1.

## Files

- `src/index.ts`: the Worker fetch and scheduled handlers.
- `schema.sql`: the D1 table and index.
- `wrangler.toml`: Worker configuration with placeholder values only.
- `test/worker.test.ts`: unit tests with Node's built-in test runner.

## Run the tests

Node 22.6 or newer is needed. The test command passes the explicit type-stripping and SQLite flags so it also works on Node 22.6. There are no npm packages to install for the unit tests.

```bash
cd server/crash-reports
npm test
```

## Deploy

The main orchestrator deploys this service. The repository holds placeholders only, with no account id and no secrets.

1. Install Wrangler or use `npx wrangler@4` for each command.
2. Log in to Cloudflare with `npx wrangler@4 login`.
3. Create the D1 database with `npx wrangler@4 d1 create heffy-crash-reports`.
4. Copy the returned database id into `database_id` in `wrangler.toml` in place of `REPLACE_WITH_D1_DATABASE_ID`.
5. Apply the schema with `npx wrangler@4 d1 execute heffy-crash-reports --remote --file=schema.sql`.
6. Deploy with `npx wrangler@4 deploy`.

The cron trigger in `wrangler.toml` runs the cleanup handler once a day and deletes rows whose `received_at` is older than 90 days. The handler drops the client IP by never reading or storing it.

`wrangler.toml` disables Workers Logs, invocation logs, and Workers Logpush (`logpush = false`, `[observability.logs]`, `enabled = false`, `invocation_logs = false`, `persist = false`) so Cloudflare logging does not retain `CF-Connecting-IP` outside D1. During deployment, also exclude the final crash hostname (the `CRASH_HOST` value) from any account or zone HTTP request-log export such as Cloudflare Logpush HTTP requests, and verify the account plan's D1 recovery window (7 days on Free, 30 days on Workers Paid) matches the privacy page.
