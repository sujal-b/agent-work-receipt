import assert from "node:assert/strict";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { existsSync } from "node:fs";
import fs from "node:fs/promises";
import { syncBuiltinESMExports } from "node:module";
import { appendFile, mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createConnection, type Socket } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { DatabaseSync } from "node:sqlite";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import { promisify } from "node:util";

const execFileAsync = promisify(execFile);
const HERE = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(HERE, "..", "..");
const BRIDGE_PATH = path.join(REPO_ROOT, "plugins", "opencode", "awr-bridge.js");
const RELEASE_DAEMON_EXE = path.join(
  REPO_ROOT,
  "apps",
  "daemon",
  "target",
  "release",
  "awr-daemon.exe",
);

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function percentile(values: readonly number[], p: number): number {
  if (values.length === 0) return 0;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * p))] ?? 0;
}

interface BridgePluginModule {
  default: {
    id: string;
    setup: (ctx: {
      location?: { directory: string };
      tool?: {
        hook: (name: string, fn: (input: Record<string, unknown>) => Promise<void>) => void;
      };
      event?: {
        subscribe: (opts: {
          types: string[];
          signal?: AbortSignal;
        }) => AsyncIterable<Record<string, unknown>>;
      };
    }) => Promise<void | (() => void)>;
  };
  AwrBridgePlugin: (ctx?: {
    location?: { directory: string };
    directory?: string;
    worktree?: string;
    session?: unknown;
  }) => Promise<Record<string, (...args: unknown[]) => Promise<void>>>;
}

async function loadBridge(): Promise<BridgePluginModule> {
  const url = `${pathToFileURL(BRIDGE_PATH).href}?bust=${Date.now()}-${Math.random()}`;
  return (await import(url)) as BridgePluginModule;
}

async function connectPipe(pipeName: string, timeoutMs = 15_000): Promise<Socket> {
  const full = `\\\\.\\pipe\\${pipeName}`;
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      return await new Promise<Socket>((resolve, reject) => {
        const c = createConnection(full);
        c.once("error", (e) => {
          c.destroy();
          reject(e);
        });
        c.once("connect", () => resolve(c));
      });
    } catch {
      await sleep(75);
    }
  }
  throw new Error(`pipe connect timeout: ${full}`);
}

function makeRpc(sock: Socket): (
  method: string,
  params?: unknown,
) => Promise<{
  resp: Record<string, unknown>;
  ms: number;
}> {
  let buf = "";
  const waiters: Array<(line: string | null) => void> = [];
  const queue: string[] = [];
  sock.on("data", (chunk: Buffer) => {
    buf += chunk.toString("utf8");
    let idx: number;
    while ((idx = buf.indexOf("\n")) >= 0) {
      const l = buf.slice(0, idx).replace(/\r$/, "");
      buf = buf.slice(idx + 1);
      const w = waiters.shift();
      if (w) w(l);
      else queue.push(l);
    }
  });
  sock.on("end", () => {
    while (waiters.length) {
      const w = waiters.shift();
      if (w) w(null);
    }
  });
  let seq = 0;
  return async (method: string, params?: unknown) => {
    seq += 1;
    const payload =
      params === undefined ? { id: `st-${seq}`, method } : { id: `st-${seq}`, method, params };
    const t0 = performance.now();
    sock.write(`${JSON.stringify(payload)}\n`);
    const line = await new Promise<string | null>((resolve, reject) => {
      if (queue.length > 0) {
        resolve(queue.shift() ?? null);
        return;
      }
      const timer = setTimeout(() => reject(new Error(`RPC timeout: ${method}`)), 10_000);
      waiters.push((l) => {
        clearTimeout(timer);
        resolve(l);
      });
    });
    const ms = performance.now() - t0;
    if (line === null) throw new Error(`EOF on ${method}`);
    return { resp: JSON.parse(line) as Record<string, unknown>, ms };
  };
}

async function hardKillProcess(proc: ChildProcess): Promise<void> {
  const pid = proc.pid;
  if (pid === undefined) return;
  if (proc.exitCode === null) {
    if (process.platform === "win32") {
      await execFileAsync("taskkill", ["/PID", String(pid), "/F", "/T"], {
        timeout: 15_000,
      }).catch(() => undefined);
    } else {
      proc.kill("SIGKILL");
    }
  }
  if (proc.exitCode === null) {
    await new Promise<void>((resolve) => {
      const timer = setTimeout(resolve, 5000);
      proc.once("exit", () => {
        clearTimeout(timer);
        resolve();
      });
    });
  }
}

void test("awr-bridge 100x adversarial secret redaction + 10MB ReDoS bomb stays under 800ms with 0 leaks", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-bridge-redact-"));
  const spool = path.join(tmp, "opencode-spool.jsonl");
  const prevEnv = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;

  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};

    const secretMarkers = [
      "canary_bearer_jwt_eyJhbGciOiJIUzI1NiJ9",
      "canary_basic_dXNlcjpwYXNz",
      "tf_sk_canary_998877665544332211",
      "sk-proj-canarySecretProjectKey123456",
      "ghp_canaryGitHubPersonalAccessToken999",
      "github_pat_canaryFineGrainedToken12345678",
      "AKIAIOSFODNN7CANARY1",
      "AIzaSyCanaryGoogleApiKey1234567890",
      "xoxb-1234567890-canarySlackToken",
      "my space separated secret pass 123",
      "json_escaped_secret_value_9988",
      "url_embedded_pass_987",
      "url_query_tok_112233",
      "url_query_key_445566",
      "MIIEvgIBADANBgkqhkiG9w0BAQEFAASCanaryKey",
      "redos_tail_bearer_secret_77665544",
    ];

    const hostileEvents: Array<Record<string, unknown>> = [
      {
        type: "form.created",
        data: {
          form: {
            id: "frm_1",
            sessionID: "ses_adv_1",
            title: `Approve Authorization: Bearer ${secretMarkers[0]}`,
          },
        },
      },
      {
        type: "session.inbox.enqueued",
        data: {
          sessionID: "ses_adv_1",
          item: {
            type: "user",
            payload: {
              text: `PASSWORD="${secretMarkers[9]}" https://admin:${secretMarkers[11]}@git.local/r?token=${secretMarkers[12]}&api_key=${secretMarkers[13]}`,
            },
          },
        },
      },
      {
        type: "session.execution.failed",
        data: {
          sessionID: "ses_adv_1",
          error: {
            message: `{\\"apiKey\\":\\"${secretMarkers[10]}\\"} failed with ${secretMarkers[2]} and ${secretMarkers[3]}`,
          },
        },
      },
    ];

    cleanup = await plugin.default.setup({
      location: { directory: "C:\\workspace\\redaction-test" },
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
      event: {
        subscribe: () => ({
          async *[Symbol.asyncIterator]() {
            await Promise.resolve();
            for (const ev of hostileEvents) yield ev;
          },
        }),
      },
    });

    const t0 = performance.now();
    const afterHook = hooks["execute.after"];
    assert.ok(afterHook, "execute.after hook must register");

    const bigPadding = "A".repeat(10_000_000);
    await afterHook({
      sessionID: "ses_adv_1",
      tool: "shell",
      id: "call_adv_1",
      input: {
        command: `curl -H "Authorization: Basic ${secretMarkers[1]}" -H "x: ${secretMarkers[4]}" -H "y: ${secretMarkers[5]}"`,
        description: `Run ${secretMarkers[6]} ${secretMarkers[7]} ${secretMarkers[8]}`,
      },
      status: "completed",
      result: {
        output: `-----BEGIN RSA PRIVATE KEY-----\n${secretMarkers[14]}\n-----END RSA PRIVATE KEY-----\n${bigPadding}\nBearer ${secretMarkers[15]}`,
        metadata: { exit: 0 },
      },
    });
    await sleep(80);
    const elapsedMs = performance.now() - t0;

    const raw = await readFile(spool, "utf8");
    for (const marker of secretMarkers) {
      assert.equal(
        raw.includes(marker),
        false,
        `CRITICAL REDACTION ESCAPE: spool leaked secret marker "${marker}"`,
      );
    }
    assert.ok(
      elapsedMs <= 800,
      `redaction + 10MB ReDoS bomb took ${elapsedMs.toFixed(1)}ms (exceeded 800ms threshold)`,
    );
  } finally {
    if (typeof cleanup === "function") cleanup();
    await sleep(50);
    if (prevEnv === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevEnv;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test("awr-bridge structured redaction: hyphenated keys, escaping, boundaries, accessors, tokens & idempotency", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-bridge-h7-m1-"));
  const spool = path.join(tmp, "opencode-spool.jsonl");
  const prevEnv = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;

  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};
    const canaries: string[] = [];
    const mk = (label: string): string => {
      const value = `opaque_${label}_7f3a9c2e1b`;
      canaries.push(value);
      return value;
    };

    const keyPrefix = '{"x-api-key":"';
    const headPad = "H".repeat(8192 - keyPrefix.length - 8);
    const headCanary = "SPLITHEAD_" + "z".repeat(30) + "_END";
    const tailCanary = "X".repeat(10) + "SPLITTAIL_SECRET" + "Y".repeat(20);
    const tailPadLen = 8192 - tailCanary.length - 2 + 10;
    const headTitle = headPad + keyPrefix + headCanary + '"}' + "M".repeat(70000);
    const tailTitle = "M".repeat(70000) + keyPrefix + tailCanary + '"}' + "Q".repeat(tailPadLen);
    canaries.push("SPLITHEAD_", "SPLITTAIL_SECRET");

    const hostileEvents: Array<Record<string, unknown>> = [
      { type: "session.renamed", data: { sessionID: "ses_bounds", title: headTitle } },
      { type: "session.renamed", data: { sessionID: "ses_bounds", title: tailTitle } },
      {
        type: "session.usage.updated",
        data: { sessionID: "ses_usage", tokens: { input: 12, output: 34 } },
      },
    ];

    cleanup = await plugin.default.setup({
      location: { directory: "C:\\workspace\\redaction-structured" },
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
      event: {
        subscribe: () => ({
          async *[Symbol.asyncIterator]() {
            await Promise.resolve();
            for (const ev of hostileEvents) yield ev;
          },
        }),
      },
    });

    const afterHook = hooks["execute.after"];
    assert.ok(afterHook, "execute.after hook must register");

    const readLines = async (): Promise<Array<Record<string, unknown>>> => {
      if (!existsSync(spool)) return [];
      const raw = await readFile(spool, "utf8");
      return raw
        .trim()
        .split("\n")
        .filter(Boolean)
        .map((line) => JSON.parse(line) as Record<string, unknown>);
    };

    const callAfter = async (
      sessionID: string,
      callID: string,
      output: string,
      input: Record<string, unknown> = { command: "echo ok" },
    ): Promise<void> => {
      await afterHook({
        sessionID,
        tool: "bash",
        id: callID,
        input,
        status: "completed",
        result: { output, metadata: { exit: 0 } },
      });
    };

    const vectors: string[] = [];
    const c1 = mk("x_api_key");
    vectors.push(`{"x-api-key":"${c1}"}`);
    const c2 = mk("api_key");
    vectors.push(`{"api-key":"${c2}"}`);
    const c3 = mk("x_goog");
    vectors.push(`{\n  "x-goog-api-key": "${c3}"\n}`);
    const c4 = mk("auth_header");
    vectors.push(`{"auth-header":"${c4}"}`);
    const c5 = mk("set_cookie");
    vectors.push(`{"set-cookie":"sid=${c5}"}`);
    const c6 = mk("credential");
    vectors.push(`{"credential":"${c6}"}`);
    const c7 = mk("passphrase");
    vectors.push(`{"passphrase":"${c7}"}`);
    const c8 = mk("cookie_unquoted");
    vectors.push(`Cookie: sid=${c8}`);
    const c9 = mk("escaped_1");
    vectors.push(JSON.stringify({ "x-api-key": c9 }).replace(/"/g, '\\"'));
    const c10 = mk("escaped_2");
    const s0 = JSON.stringify({ "x-api-key": c10 });
    vectors.push(JSON.stringify(JSON.stringify(s0)).slice(1, -1));
    const c2b = mk("escaped_2bs");
    vectors.push('{\\\\"x-api-key\\\\":\\\\"' + c2b + '\\\\"}');
    const c11 = mk("embedded_quote");
    vectors.push('{"x-api-key":"abc\\"' + c11 + '"}');
    const c12 = "987654321987";
    canaries.push(c12);
    vectors.push(`{"x-api-key":${c12}}`);
    const longSecret = "LONGOPAQUE_" + "x".repeat(5000) + "_ENDLONG";
    canaries.push("LONGOPAQUE_", "_ENDLONG");
    vectors.push(`{"x-api-key":"${longSecret}"}`);
    const c14 = mk("unterminated");
    vectors.push(`{"x-api-key":"${c14}`);
    const c15 = mk("credential_unquoted");
    vectors.push(`credential: ${c15}`);
    const c16 = mk("passphrase_unquoted");
    vectors.push(`passphrase: ${c16}`);

    for (let i = 0; i < vectors.length; i++) {
      await callAfter("ses_vectors", `call_vec_${i}`, vectors[i] ?? "");
    }

    let lines: Array<Record<string, unknown>> = [];
    const preservedText =
      "contextTokens: 1234 inputToken: 56 maxTokens: 789 secretary: keep_sec primaryKey: id_keep_123";
    await callAfter("ses_preserve", "call_preserve_text", preservedText);
    lines = await readLines();
    const preserveLine = lines.find((line) => line["callID"] === "call_preserve_text");
    assert.ok(preserveLine, "preservation event must be emitted");
    assert.equal(preserveLine["output"], preservedText);

    const m1Command = {
      env: { MY_SECRET: "M1_CMD_SECRET_A", API_KEY: "M1_CMD_SECRET_B" },
      cmd: "curl",
      password: "M1_CMD_SECRET_C",
      blob: "b".repeat(4000),
    };
    const m1Description = {
      password: "M1_DESC_SECRET_A",
      "x-api-key": "M1_DESC_SECRET_B",
      headers: { "X-Auth-Token": "M1_DESC_SECRET_C" },
      blob: "d".repeat(4000),
    };
    canaries.push(
      "M1_CMD_SECRET_A",
      "M1_CMD_SECRET_B",
      "M1_CMD_SECRET_C",
      "M1_DESC_SECRET_A",
      "M1_DESC_SECRET_B",
      "M1_DESC_SECRET_C",
    );
    await callAfter("ses_m1", "call_m1", "ok", {
      command: m1Command,
      description: m1Description,
    });
    lines = await readLines();
    const m1Line = lines.find((line) => line["callID"] === "call_m1");
    assert.ok(m1Line, "M1 object-valued tool event must be emitted");
    assert.equal(m1Line["command"], null, "object input must not become shell evidence");
    assert.equal(typeof m1Line["detail"], "string", "display detail must remain a string");
    assert.equal(typeof m1Line["toolTitle"], "string", "toolTitle must remain a string");
    const m1CommandText = m1Line["detail"] as string;
    const m1TitleText = m1Line["toolTitle"] as string;
    assert.ok(m1CommandText.length <= 200, "command detail must be capped after redaction");
    assert.ok(m1TitleText.length <= 160, "toolTitle must be capped after redaction");
    assert.ok(m1CommandText.includes('"cmd":"curl"'));
    assert.ok(m1CommandText.includes("[REDACTED]"));
    assert.ok(m1TitleText.includes("[REDACTED]"));

    let getterCalls = 0;
    const accessorObj: Record<string, unknown> = {
      get password() {
        getterCalls += 1;
        throw new Error("password getter must not run");
      },
      get label() {
        getterCalls += 1;
        throw new Error("label getter must not run");
      },
    };
    Object.defineProperty(accessorObj, "__proto__", {
      value: { polluted: "PROTO_VALUE" },
      enumerable: true,
      configurable: true,
      writable: true,
    });
    await callAfter("ses_accessors", "call_accessors", "ok", {
      command: "echo ok",
      description: accessorObj,
    });
    lines = await readLines();
    const accLine = lines.find((line) => line["callID"] === "call_accessors");
    assert.ok(accLine, "accessor event must be emitted");
    assert.equal(getterCalls, 0, "getters must never be invoked during redaction");
    const accTitle = accLine["toolTitle"] as string;
    assert.ok(accTitle.includes('"password":"[REDACTED]"'));
    assert.ok(accTitle.includes('"label":"[Accessor]"'));
    assert.ok(accTitle.includes('"__proto__":{"polluted":"PROTO_VALUE"}'));
    assert.equal(({} as Record<string, unknown>)["polluted"], undefined);
    assert.equal(Object.prototype.hasOwnProperty.call(Object.prototype, "polluted"), false);

    const tokenArrayCanary = "TOKEN_ARRAY_CANARY_8899";
    canaries.push(tokenArrayCanary);
    await callAfter("ses_tokens", "call_tokens_array", "ok", {
      command: "echo ok",
      description: {
        tokens: [tokenArrayCanary],
        contextTokens: 1234,
        inputToken: 56,
        maxTokens: 789,
        secretary: "keep_sec",
        primaryKey: "id_keep_123",
      },
    });
    await callAfter("ses_tokens", "call_tokens_usage", "ok", {
      command: "echo ok",
      description: { tokens: { input: 7, output: 9 } },
    });
    const tokenStringCanary = mk("token_string");
    await callAfter("ses_tokens", "call_tokens_string", "ok", {
      command: "echo ok",
      description: { tokens: tokenStringCanary, contextTokens: "1234" },
    });
    lines = await readLines();
    const tokenArrayLine = lines.find((line) => line["callID"] === "call_tokens_array");
    const tokenUsageLine = lines.find((line) => line["callID"] === "call_tokens_usage");
    const tokenStringLine = lines.find((line) => line["callID"] === "call_tokens_string");
    assert.ok(tokenArrayLine && tokenUsageLine && tokenStringLine);
    const tokenArrayTitle = tokenArrayLine["toolTitle"] as string;
    assert.ok(tokenArrayTitle.includes('"tokens":"[REDACTED]"'));
    assert.ok(tokenArrayTitle.includes('"contextTokens":1234'));
    assert.ok(tokenArrayTitle.includes('"inputToken":56'));
    assert.ok(tokenArrayTitle.includes('"maxTokens":789'));
    assert.ok(tokenArrayTitle.includes('"secretary":"keep_sec"'));
    assert.ok(tokenArrayTitle.includes('"primaryKey":"id_keep_123"'));
    assert.ok((tokenUsageLine["toolTitle"] as string).includes('"tokens":{"input":7,"output":9}'));
    const tokenStringTitle = tokenStringLine["toolTitle"] as string;
    assert.ok(tokenStringTitle.includes('"tokens":"[REDACTED]"'));
    assert.ok(tokenStringTitle.includes('"contextTokens":"1234"'));

    const idemA = mk("idem_key");
    const idemB = mk("idem_cookie");
    const seed = `{"x-api-key":"${idemA}"} Cookie: sid=${idemB} password=abc`;
    await callAfter("ses_idem", "call_idem_1", seed, { command: seed, description: seed });
    lines = await readLines();
    const idem1 = lines.find((line) => line["callID"] === "call_idem_1");
    assert.ok(idem1);
    const firstCommand = idem1["command"];
    const firstTitle = idem1["toolTitle"];
    const firstOutput = idem1["output"];
    assert.equal(typeof firstCommand, "string");
    assert.equal(typeof firstTitle, "string");
    assert.equal(typeof firstOutput, "string");
    assert.ok((firstCommand as string).includes("[REDACTED]"));
    await callAfter("ses_idem", "call_idem_2", firstOutput as string, {
      command: firstCommand,
      description: firstTitle,
    });
    lines = await readLines();
    const idem2 = lines.find((line) => line["callID"] === "call_idem_2");
    assert.ok(idem2);
    assert.equal(idem2["command"], firstCommand, "redaction must be idempotent for command");
    assert.equal(idem2["toolTitle"], firstTitle, "redaction must be idempotent for toolTitle");
    assert.equal(idem2["output"], firstOutput, "redaction must be idempotent for output");

    const deadline = Date.now() + 5000;
    let eventsReady = false;
    while (Date.now() < deadline) {
      lines = await readLines();
      const renamed = lines.filter(
        (line) => line["sessionID"] === "ses_bounds" && line["type"] === "renamed",
      );
      const usage = lines.find(
        (line) => line["sessionID"] === "ses_usage" && line["type"] === "usage",
      );
      if (renamed.length >= 2 && usage) {
        assert.equal(usage["contextTokens"], 46);
        assert.equal(typeof usage["contextTokens"], "number");
        eventsReady = true;
        break;
      }
      await sleep(25);
    }
    assert.equal(eventsReady, true, "boundary and usage events must be spooled");

    const raw = await readFile(spool, "utf8");
    for (const marker of canaries) {
      assert.equal(
        raw.includes(marker),
        false,
        `CRITICAL REDACTION ESCAPE: spool leaked canary "${marker}"`,
      );
    }
  } finally {
    if (typeof cleanup === "function") cleanup();
    await sleep(50);
    if (prevEnv === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevEnv;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test("awr-bridge redaction fixes: container budget, multi-cookie, literals and token counters", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-bridge-fixes-"));
  const spool = path.join(tmp, "opencode-spool.jsonl");
  const prevEnv = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;

  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};
    cleanup = await plugin.default.setup({
      location: { directory: "C:\\workspace\\redaction-fixes" },
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
    });
    const afterHook = hooks["execute.after"];
    assert.ok(afterHook, "execute.after hook must register");

    const callAfter = async (callID: string, output: string): Promise<number> => {
      const t0 = performance.now();
      await afterHook({
        sessionID: "ses_fixes",
        tool: "bash",
        id: callID,
        input: { command: "echo ok" },
        status: "completed",
        result: { output, metadata: { exit: 0 } },
      });
      return performance.now() - t0;
    };
    const readLines = async (): Promise<Array<Record<string, unknown>>> => {
      const raw = await readFile(spool, "utf8");
      return raw
        .trim()
        .split("\n")
        .filter(Boolean)
        .map((line) => JSON.parse(line) as Record<string, unknown>);
    };

    const preserved =
      '{"auth": null} {"auth": true} {"auth": false} {"cookieBanner": true} {"usedTokens": 1234} {"cachedInputTokens": 456}';
    await callAfter("call_preserved", preserved);

    const cookieCanaries = ["FIRSTCOOKIE999", "SECONDCOOKIE999", "THIRDCOOKIE999"];
    await callAfter(
      "call_cookie",
      `Cookie: a=${cookieCanaries[0]}; b=${cookieCanaries[1]}; c=${cookieCanaries[2]}`,
    );
    await callAfter("call_set_cookie", "Set-Cookie: sid=SETCOOKIE999; Path=/; HttpOnly");

    const fallbackCanaries = ["APIKEY_FALLBACK_SECRET", "SECRETKEY_FALLBACK_SECRET"];
    await callAfter(
      "call_fallback_keys",
      `API_KEY=${fallbackCanaries[0]} SECRET_KEY=${fallbackCanaries[1]} primaryKey: id_keep_123 cacheKey: ck sortKey: sk foreignKey: fk publicKey: pk key: bare_key_keep`,
    );

    const unclosedCanary = "UNCLOSED_CONTAINER_SECRET_3321";
    await callAfter("call_unclosed", `password: {"nested": "${unclosedCanary}"`);

    await callAfter("call_warmup", "warmup " + "A".repeat(1024));
    const smallBomb = "token:{ ".repeat(1000);
    const largeBomb = "token:{ ".repeat(6000);
    const smallSamples: number[] = [];
    const largeSamples: number[] = [];
    for (let i = 0; i < 5; i++) {
      smallSamples.push(await callAfter(`call_bomb_small_${i}`, smallBomb));
      largeSamples.push(await callAfter(`call_bomb_large_${i}`, largeBomb));
    }
    const smallMedian = percentile(smallSamples, 0.5);
    const largeMedian = percentile(largeSamples, 0.5);
    assert.ok(
      largeMedian < 100,
      `48KB "token:{ " bomb took ${largeMedian.toFixed(2)}ms (expected < 100ms)`,
    );
    assert.ok(
      largeMedian <= Math.max(40, smallMedian * 20),
      `48KB bomb scaled super-linearly: 8KB=${smallMedian.toFixed(2)}ms 48KB=${largeMedian.toFixed(2)}ms`,
    );

    const lines = await readLines();
    const lineFor = (callID: string): Record<string, unknown> | undefined =>
      lines.find((line) => line["callID"] === callID);
    const preservedLine = lineFor("call_preserved");
    assert.ok(preservedLine);
    assert.equal(
      preservedLine["output"],
      preserved,
      "JSON literals and *Tokens counters must be preserved",
    );
    const cookieLine = lineFor("call_cookie");
    assert.ok(cookieLine);
    assert.equal(
      cookieLine["output"],
      "Cookie: [REDACTED]",
      "multi-value Cookie header must be fully redacted",
    );
    const setCookieLine = lineFor("call_set_cookie");
    assert.ok(setCookieLine);
    assert.equal(setCookieLine["output"], "Set-Cookie: [REDACTED]; Path=/; HttpOnly");
    const fallbackLine = lineFor("call_fallback_keys");
    assert.ok(fallbackLine);
    const fallbackOutput = fallbackLine["output"] as string;
    assert.ok(fallbackOutput.includes("API_KEY=[REDACTED]"));
    assert.ok(fallbackOutput.includes("SECRET_KEY=[REDACTED]"));
    assert.ok(fallbackOutput.includes("primaryKey: id_keep_123"));
    assert.ok(fallbackOutput.includes("cacheKey: ck"));
    assert.ok(fallbackOutput.includes("sortKey: sk"));
    assert.ok(fallbackOutput.includes("foreignKey: fk"));
    assert.ok(fallbackOutput.includes("publicKey: pk"));
    assert.ok(fallbackOutput.includes("key: bare_key_keep"));
    const unclosedLine = lineFor("call_unclosed");
    assert.ok(unclosedLine);
    assert.equal(unclosedLine["output"], "password: [REDACTED]");

    const raw = await readFile(spool, "utf8");
    for (const marker of [...cookieCanaries, ...fallbackCanaries, "SETCOOKIE999", unclosedCanary]) {
      assert.equal(raw.includes(marker), false, `redaction escape: "${marker}" leaked`);
    }
  } finally {
    if (typeof cleanup === "function") cleanup();
    await sleep(50);
    if (prevEnv === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevEnv;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test("awr-bridge redaction scanner stays linear across adversarial shapes", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-bridge-linear-"));
  const spool = path.join(tmp, "opencode-spool.jsonl");
  const prevEnv = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;

  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};
    cleanup = await plugin.default.setup({
      location: { directory: "C:\\workspace\\redaction-linear" },
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
    });
    const afterHook = hooks["execute.after"];
    assert.ok(afterHook, "execute.after hook must register");

    const shapes: Array<[string, (size: number) => string]> = [
      ["unterminated-quoted", (n) => '{"x-api-key":"' + "\\a".repeat(Math.floor(n / 2))],
      [
        "repeated-json",
        (n) => '{"x-api-key":"x"}'.repeat(Math.max(1, Math.ceil(n / '{"x-api-key":"x"}'.length))),
      ],
      ["unquoted-cookie", (n) => "Cookie: " + "A".repeat(n)],
      [
        "nested-containers",
        (n) => '{"password":' + "{".repeat(Math.floor(n / 2)) + "}".repeat(Math.floor(n / 2)),
      ],
      ["backslash-run", (n) => '{"api_key":"' + "\\\\".repeat(Math.floor(n / 2))],
    ];

    let callSeq = 0;
    const measure = async (text: string): Promise<number> => {
      callSeq += 1;
      const t0 = performance.now();
      await afterHook({
        sessionID: "ses_linear",
        tool: "bash",
        id: `call_linear_${callSeq}`,
        input: { command: "echo ok" },
        status: "completed",
        result: { output: text, metadata: { exit: 0 } },
      });
      return performance.now() - t0;
    };

    await measure("warmup " + "A".repeat(8192));
    const smallSize = 64 * 1024;
    const largeSize = 512 * 1024;
    for (const [name, build] of shapes) {
      const smallText = build(smallSize);
      const largeText = build(largeSize);
      const smallSamples: number[] = [];
      const largeSamples: number[] = [];
      for (let i = 0; i < 3; i++) {
        smallSamples.push(await measure(smallText));
        largeSamples.push(await measure(largeText));
      }
      smallSamples.sort((a, b) => a - b);
      largeSamples.sort((a, b) => a - b);
      const smallMs = smallSamples[1] ?? 0;
      const largeMs = largeSamples[1] ?? 0;
      assert.ok(
        largeMs <= 400,
        `${name} 512KiB scan took ${largeMs.toFixed(1)}ms (exceeded 400ms)`,
      );
      assert.ok(
        largeMs <= Math.max(50, smallMs * 48),
        `${name} scaled super-linearly: 64KiB=${smallMs.toFixed(2)}ms 512KiB=${largeMs.toFixed(2)}ms`,
      );
    }
  } finally {
    if (typeof cleanup === "function") cleanup();
    await sleep(50);
    if (prevEnv === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevEnv;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test("awr-bridge deterministic fuzz: 250 secret-context combinations never leak and stay idempotent", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-bridge-fuzz-"));
  const spool = path.join(tmp, "opencode-spool.jsonl");
  const prevEnv = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;

  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};
    cleanup = await plugin.default.setup({
      location: { directory: "C:\\workspace\\redaction-fuzz" },
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
    });
    const afterHook = hooks["execute.after"];
    assert.ok(afterHook, "execute.after hook must register");

    let seed = 0x9e3779b9;
    const rand = (): number => {
      seed ^= seed << 13;
      seed ^= seed >>> 17;
      seed ^= seed << 5;
      return seed >>> 0;
    };
    const pick = <T>(items: readonly T[]): T => items[rand() % items.length]!;

    const contexts: Array<(s: string) => string> = [
      (s) => `{"x-api-key":"${s}"}`,
      (s) => `"x-api-key": "${s}"`,
      (s) => `x-api-key=${s}`,
      (s) => `Authorization: Bearer ${s}`,
      (s) => `Bearer ${s}`,
      (s) => `Cookie: sid=${s}`,
      (s) => `Set-Cookie: sid=${s}; Path=/`,
      (s) => `https://admin:${s}@git.local/repo`,
      (s) => `https://git.local/repo?token=${s}`,
      (s) => `-----BEGIN RSA PRIVATE KEY-----\n${s}\n-----END RSA PRIVATE KEY-----`,
      (s) => `sk-proj-${s}`,
      (s) => `ghp_${s}`,
      (s) => `password: "${s}"`,
      (s) => `passphrase=${s}`,
      (s) => `credential: ${s}`,
      (s) => `{"auth-header":"${s}"}`,
      (s) => `x-goog-api-key: ${s}`,
      (s) => `API_KEY=${s} SECRET_KEY=${s}`,
      (s) => `eyJ${s}.eyJ${s}.abc12345`,
    ];
    const fillers: readonly string[] = [
      "clean context ",
      "request ok ",
      "M".repeat(64),
      "A".repeat(300),
      "line\n",
      '{"note":"ok"} ',
      "\\",
      '"',
      "'",
      " ",
      "=",
      ":",
      "passwordLoose ",
      "contextTokens: 123 ",
    ];
    const separators: readonly string[] = [" ", "\n", "; ", " | ", '{"note":"ok"} '];

    interface FuzzCase {
      callID: string;
      secrets: string[];
      text: string;
    }
    const cases: FuzzCase[] = [];
    for (let i = 0; i < 250; i++) {
      const secretA = `CANARY${i}A${(rand() % 100000).toString(36)}zz`;
      const secretB = `CANARY${i}B${(rand() % 100000).toString(36)}zz`;
      let pre = "";
      let post = "";
      for (let k = 0; k < rand() % 6; k++) pre += pick(fillers);
      for (let k = 0; k < rand() % 6; k++) post += pick(fillers);
      const sep = pick(separators);
      const text = pre + sep + pick(contexts)(secretA) + sep + pick(contexts)(secretB) + sep + post;
      const callID = `call_fuzz_${i}`;
      cases.push({ callID, secrets: [secretA, secretB], text });
      await afterHook({
        sessionID: "ses_fuzz",
        tool: "bash",
        id: callID,
        input: { command: "echo ok" },
        status: "completed",
        result: { output: text, metadata: { exit: 0 } },
      });
    }

    const readLines = async (): Promise<Array<Record<string, unknown>>> => {
      const raw = await readFile(spool, "utf8");
      return raw
        .trim()
        .split("\n")
        .filter(Boolean)
        .map((line) => JSON.parse(line) as Record<string, unknown>);
    };

    const firstLines = await readLines();
    const raw = await readFile(spool, "utf8");
    for (const item of cases) {
      for (const secret of item.secrets) {
        assert.equal(
          raw.includes(secret),
          false,
          `fuzz redaction escape: ${item.callID} leaked "${secret}"`,
        );
      }
    }

    const firstByCall = new Map(firstLines.map((line) => [String(line["callID"]), line["output"]]));
    for (const item of cases) {
      await afterHook({
        sessionID: "ses_fuzz_idem",
        tool: "bash",
        id: `call_idem_${item.callID}`,
        input: { command: "echo ok" },
        status: "completed",
        result: { output: firstByCall.get(item.callID), metadata: { exit: 0 } },
      });
    }
    const secondLines = await readLines();
    const secondByCall = new Map(
      secondLines.map((line) => [String(line["callID"]), line["output"]]),
    );
    for (const item of cases) {
      assert.equal(
        secondByCall.get(`call_idem_${item.callID}`),
        firstByCall.get(item.callID),
        `redaction must be idempotent for ${item.callID}`,
      );
    }
  } finally {
    if (typeof cleanup === "function") cleanup();
    await sleep(50);
    if (prevEnv === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevEnv;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test("awr-bridge setup passes an AbortSignal to event.subscribe and returns cleanup", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-bridge-lifecycle-"));
  const spool = path.join(tmp, "opencode-spool.jsonl");
  const prevEnv = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;

  try {
    const plugin = await loadBridge();
    let subscribeOpts: { types: string[]; signal?: AbortSignal } | undefined;
    const cleanup = await plugin.default.setup({
      location: { directory: "C:\\workspace\\lifecycle" },
      tool: {
        hook: () => undefined,
      },
      event: {
        subscribe: (opts) => {
          subscribeOpts = opts;
          return {
            [Symbol.asyncIterator]: () => ({
              next: () =>
                new Promise<IteratorResult<Record<string, unknown>>>((resolve) => {
                  const signal = opts.signal;
                  if (!signal || signal.aborted) {
                    resolve({ done: true, value: undefined });
                    return;
                  }
                  signal.addEventListener(
                    "abort",
                    () => resolve({ done: true, value: undefined }),
                    {
                      once: true,
                    },
                  );
                }),
            }),
          };
        },
      },
    });

    assert.equal(typeof cleanup, "function", "setup must return a cleanup function");
    assert.ok(subscribeOpts, "event.subscribe must be called");
    assert.ok(Array.isArray(subscribeOpts.types), "event types filter must be passed");
    assert.equal(subscribeOpts.types.includes("session.tool.called"), true);
    assert.equal(subscribeOpts.signal?.aborted, false);
    if (typeof cleanup === "function") cleanup();
    assert.equal(subscribeOpts.signal?.aborted, true, "cleanup must abort the subscription");
  } finally {
    await sleep(50);
    if (prevEnv === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevEnv;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test("awr-bridge applies line and byte backpressure while append is blocked", async (t) => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-pressure-"));
  const prev = process.env["AWR_OPENCODE_SPOOL"];
  const original = fs.appendFile;
  try {
    for (const wide of [false, true]) {
      const spool = path.join(tmp, `${wide}.jsonl`);
      process.env["AWR_OPENCODE_SPOOL"] = spool;
      const plugin = await loadBridge();
      let start!: () => void;
      const writing = new Promise<void>((resolve) => {
        start = resolve;
      });
      let release!: () => void;
      const blocked = new Promise<void>((resolve) => {
        release = resolve;
      });
      let pulled = 0;
      const total = wide ? 600 : 2200;
      const title = wide ? "界".repeat(3000) : "short";
      const writer = t.mock.method(
        fs,
        "appendFile",
        async (...args: Parameters<typeof original>) => {
          start();
          await blocked;
          return original(...args);
        },
      );
      syncBuiltinESMExports();
      let cleanup: void | (() => void) = undefined;
      try {
        cleanup = await plugin.default.setup({
          event: {
            subscribe: async function* () {
              await writing;
              for (; pulled < total; pulled++) {
                yield { type: "session.created", data: { sessionID: String(pulled), title } };
              }
            },
          },
        });
        const hooks = await plugin.AwrBridgePlugin();
        const prompt = hooks["chat.message"];
        assert.ok(prompt);
        await writing;
        await new Promise<void>((resolve) => setImmediate(resolve));
        const paused = pulled;
        const hook = prompt({ sessionID: "hook" });
        await new Promise<void>((resolve) => setImmediate(resolve));
        release();
        await hook;
        assert.ok(paused > 1 && paused < total, `paused at ${paused} of ${total}`);
        assert.ok(
          wide
            ? paused <= Math.floor((4 * 1024 * 1024) / Buffer.byteLength(title))
            : paused === 2048,
        );
        const rows = (await readFile(spool, "utf8"))
          .trim()
          .split("\n")
          .map((line) => JSON.parse(line) as { seq: number; sessionID: string });
        assert.equal(rows.length, total + 2);
        assert.equal(rows[paused + 2]?.sessionID, "hook");
        rows.forEach((row, i) => assert.equal(row.seq, i + 1));
      } finally {
        cleanup?.();
        release();
        writer.mock.restore();
        syncBuiltinESMExports();
      }
    }
  } finally {
    if (prev === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prev;
    await rm(tmp, { recursive: true, force: true });
  }
});

void test("awr-bridge 100x burst: 10,000 mixed/orphaned/circular events complete within latency & heap caps", async (t) => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-bridge-burst-"));
  const spool = path.join(tmp, "opencode-spool.jsonl");
  const prevEnv = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;

  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};

    const circular: Record<string, unknown> = { sessionID: "ses_circ" };
    circular["self"] = circular;

    const totalEvents = 10_000;
    const heapBefore = process.memoryUsage().heapUsed;
    const t0 = performance.now();

    cleanup = await plugin.default.setup({
      location: { directory: "C:\\workspace\\burst" },
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
      event: {
        subscribe: () => ({
          async *[Symbol.asyncIterator]() {
            await Promise.resolve();
            for (let i = 0; i < totalEvents; i++) {
              const sid = `ses_burst_${i % 1500}`;
              if (i % 3 === 0) {
                // Orphaned tool.input.started with no completion (tests bounded callNames map)
                yield {
                  type: "session.tool.input.started",
                  data: { sessionID: sid, id: `call_orphan_${i}`, name: "subagent" },
                };
              } else if (i % 3 === 1) {
                yield {
                  type: "session.tool.called",
                  data: { sessionID: sid, id: `call_orphan_${i - 1}`, input: {} },
                };
              } else if (i === 500) {
                yield {
                  type: "session.execution.failed",
                  data: { sessionID: sid, error: { message: "err", big: BigInt(42) } },
                };
                yield circular;
              } else {
                yield {
                  type: "session.execution.started",
                  data: { sessionID: sid },
                };
              }
            }
          },
        }),
      },
    });

    // Count only complete records. A read may overlap a multi-line append.
    const deadline = Date.now() + 8000;
    let checkpoint = 0;
    let checkpointLines = 0;
    let lines: string[] = [];
    while (Date.now() < deadline) {
      if (existsSync(spool)) {
        const content = await readFile(spool, "utf8");
        lines = content.split("\n").slice(0, -1);
        if (!checkpoint && lines.length >= 6000 && Date.now() <= deadline) {
          checkpoint = performance.now() - t0;
          checkpointLines = lines.length;
        }
        if (lines.length >= 6667) break;
      }
      await sleep(40);
    }

    const elapsedMs = performance.now() - t0;
    const heapDeltaMiB = (process.memoryUsage().heapUsed - heapBefore) / (1024 * 1024);

    assert.ok(lines.length >= 6000, `expected >= 6000 spooled lines, got ${lines.length}`);
    assert.ok(checkpoint, "6000 complete records within 8000ms");
    assert.equal(lines.length, 6667);
    t.diagnostic(
      `checkpoint=${checkpointLines}@${checkpoint.toFixed(1)}ms full=${lines.length}@${elapsedMs.toFixed(1)}ms heap=${heapDeltaMiB.toFixed(2)}MiB`,
    );
    let sawTask = false;
    for (const [index, l] of lines.entries()) {
      const parsed = JSON.parse(l) as Record<string, unknown>;
      assert.equal(parsed["seq"], index + 1);
      if (!index) {
        assert.equal(parsed["type"], "boot");
        continue;
      }
      const i = Math.floor((index - 1) / 2) * 3 + (index % 2 ? 1 : 2);
      assert.equal(parsed["sessionID"], `ses_burst_${i % 1500}`);
      assert.equal(parsed["type"], i === 500 ? "failed" : "activity");
      if (index % 2) {
        assert.equal(parsed["tool"], "task");
        assert.equal(parsed["callID"], `call_orphan_${i - 1}`);
      }
      if (parsed["tool"] === "task") sawTask = true;
    }
    assert.equal(sawTask, true, "subagent must normalize to task during burst");
    assert.ok(
      elapsedMs <= 10_000,
      `10k bridge burst took ${elapsedMs.toFixed(1)}ms (exceeded 10000ms threshold)`,
    );
    assert.ok(
      heapDeltaMiB <= 64,
      `bridge burst heap delta ${heapDeltaMiB.toFixed(2)} MiB exceeded 64 MiB threshold`,
    );
  } finally {
    if (typeof cleanup === "function") cleanup();
    await sleep(80);
    if (prevEnv === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevEnv;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test(
  "rust daemon 100x ACID, partial-line EOF, check-authenticity, latency, and crash-recovery stress",
  { timeout: 120_000 },
  async () => {
    const daemonExe = RELEASE_DAEMON_EXE;
    assert.equal(
      existsSync(daemonExe),
      true,
      "freshly compiled release daemon binary must exist for testing latest Rust fixes",
    );

    const tmp = await mkdtemp(path.join(tmpdir(), "awr-oc-daemon-stress-"));
    const journalPath = path.join(tmp, "journal.sqlite");
    const spoolPath = path.join(tmp, "opencode-spool.jsonl");
    const pipeName = `awr-oc-stress-${process.pid}-${Date.now()}`;
    const canary = "CANARY_OC_STRESS_SECRET_991122";
    const t0 = Date.now() - 120_000;

    const evLine = (
      sid: string,
      seq: number,
      type: string,
      extra: Record<string, unknown> = {},
    ): string =>
      JSON.stringify({
        v: 1,
        boot: 777,
        seq,
        at: t0 + seq * 100,
        type,
        sessionID: sid,
        parentID: null,
        title: `Stress session ${sid}`,
        cwd: "C:/workspace/stress",
        agent: "build",
        ...extra,
      });

    const lines: string[] = [JSON.stringify({ v: 1, boot: 777, seq: 1, at: t0, type: "boot" })];

    // Session 0: authenticity & stale-check traps + 500 corrupt/garbage lines
    const sidTrap = "ses_trap_000";
    lines.push(evLine(sidTrap, 2, "created"));
    // Trap 1: non-check bash command exiting 0 MUST NOT become a check
    lines.push(
      evLine(sidTrap, 3, "tool_after", {
        tool: "bash",
        callID: "c_echo",
        status: "completed",
        exit: 0,
        command: "echo hello world",
        output: "hello world",
      }),
    );
    // Trap 2: masked failure wrapper `npm test || true` MUST NOT become an observed_pass check
    lines.push(
      evLine(sidTrap, 4, "tool_after", {
        tool: "bash",
        callID: "c_masked",
        status: "completed",
        exit: 0,
        command: "npm test || true",
        output: "1 failed",
      }),
    );
    // Trap 2b: substring echoes, filenames, prefix lookalikes, and shell operators MUST NOT become checks
    for (const [idx, fakeCmd] of [
      "echo npm test",
      "cat jest.config.js",
      "npm testing",
      "npm test ||true",
      "npm test | tee out",
    ].entries()) {
      lines.push(
        evLine(sidTrap, 40 + idx, "tool_after", {
          at: t0 + 410 + idx * 10,
          tool: "bash",
          callID: `c_fake_${idx}`,
          status: "completed",
          exit: 0,
          command: fakeCmd,
          output: "3 passed, 0 failed",
        }),
      );
    }
    // Real check passing BEFORE an edit -> must flip to stale!
    lines.push(
      evLine(sidTrap, 5, "tool_after", {
        tool: "bash",
        callID: "c_real_test",
        status: "completed",
        exit: 0,
        command: "npm test",
        output: "12 passed, 0 failed",
      }),
    );
    lines.push(
      evLine(sidTrap, 6, "tool_after", {
        tool: "edit",
        callID: "c_later_edit",
        status: "completed",
        exit: null,
        filePath: "src/app.ts",
        command: null,
        output: "",
      }),
    );

    // Interleave 500 corrupt / binary-garbage / wrong-version lines
    for (let g = 0; g < 500; g++) {
      if (g % 3 === 0) lines.push("{not valid json!!!");
      else if (g % 3 === 1) lines.push(JSON.stringify({ v: 99, type: "created", sessionID: "x" }));
      else lines.push("BINARY_GARBAGE_\x00_\x01_\x02");
    }

    // 49 additional sessions * 60 events = ~2,940 events + canary in raw outputs/diffs
    for (let s = 1; s < 50; s++) {
      const sid = `ses_burst_${String(s).padStart(3, "0")}`;
      lines.push(evLine(sid, s * 100 + 1, "created"));
      lines.push(
        evLine(sid, s * 100 + 2, "prompt", {
          text: `Fix session flow SECRET=${canary}`,
        }),
      );
      for (let k = 0; k < 56; k++) {
        lines.push(
          evLine(sid, s * 100 + 3 + k, "tool_after", {
            tool: k % 2 === 0 ? "read" : "edit",
            callID: `c_${s}_${k}`,
            status: "completed",
            exit: null,
            filePath: `src/file_${k % 8}.ts`,
            command: null,
            output: `file contents ${canary}`,
          }),
        );
      }
      lines.push(evLine(sid, s * 100 + 59, "idle", { outcome: "succeeded" }));
    }

    // Write complete lines + HALF-WRITTEN trailing line without trailing newline (ACID partial EOF test)
    const trailingFullLine = evLine(sidTrap, 7, "waiting", {
      action: "edit src/final_after_eof.ts",
    });
    const splitPoint = Math.floor(trailingFullLine.length / 2);
    const firstHalf = trailingFullLine.slice(0, splitPoint);
    const secondHalf = trailingFullLine.slice(splitPoint) + "\n";

    await mkdir(tmp, { recursive: true });
    await writeFile(spoolPath, lines.join("\n") + "\n" + firstHalf, "utf8");

    const env: NodeJS.ProcessEnv = {
      ...process.env,
      AWR_RUST_JOURNAL: journalPath,
      AWR_RUST_JOURNAL_BACKEND: "sqlite",
      AWR_RUST_PIPE_NAME: pipeName,
      AWR_OPENCODE_SPOOL: spoolPath,
      AWR_RUST_WATCH_MS: "100",
    };
    delete env["AWR_RUST_AUTO_DISCOVER"];
    delete env["AWR_RUST_SEED_JSON"];

    let daemon: ChildProcess | null = null;
    try {
      daemon = spawn(daemonExe, [], { env, stdio: ["ignore", "pipe", "pipe"] });
      const sock = await connectPipe(pipeName);
      const rpc = makeRpc(sock);

      // Verify trap session authenticity before completing partial EOF line
      const trapBefore = await rpc("get_receipt", { session_id: sidTrap });
      assert.equal(trapBefore.resp["ok"], true);
      const trapRes = trapBefore.resp["result"] as Record<string, unknown>;
      const checks = trapRes["checks"] as Array<Record<string, unknown>>;
      assert.equal(
        checks.length,
        1,
        `echo and 'npm test || true' MUST NOT create checks; got ${JSON.stringify(checks)}`,
      );
      assert.equal(checks[0]?.["runner"], "npm test");
      assert.equal(checks[0]?.["status"], "stale", "real npm test followed by edit must be stale");
      assert.equal(checks[0]?.["freshness"], "stale");

      // Complete the half-written trailing line and confirm watcher ingests it cleanly!
      await appendFile(spoolPath, secondHalf, "utf8");
      let sawWaiting = false;
      const watchDeadline = Date.now() + 5000;
      while (Date.now() < watchDeadline) {
        const list = await rpc("list_sessions", { limit: 60 });
        const sessions = (list.resp["result"] as Array<Record<string, unknown>>) ?? [];
        const trapRow = sessions.find((r) => r["session_id"] === sidTrap);
        if (trapRow?.["lifecycle"] === "waiting_reported") {
          sawWaiting = true;
          break;
        }
        await sleep(80);
      }
      assert.equal(
        sawWaiting,
        true,
        "partial trailing line completed after initial ingest MUST NOT be skipped/lost",
      );

      // Measure 100 IPC latencies under 50-session / ~3000-event load
      const rpcLatencies: number[] = [];
      for (let i = 0; i < 100; i++) {
        const targetSid = `ses_burst_${String((i % 49) + 1).padStart(3, "0")}`;
        const r = await rpc("get_receipt", { session_id: targetSid });
        assert.equal(r.resp["ok"], true);
        assert.equal(
          JSON.stringify(r.resp).includes(canary),
          false,
          "canary leaked in IPC get_receipt",
        );
        rpcLatencies.push(r.ms);
      }
      const exp = await rpc("export_receipt_markdown", { session_id: "ses_burst_001" });
      assert.equal(exp.resp["ok"], true);
      assert.equal(
        JSON.stringify(exp.resp).includes(canary),
        false,
        "canary leaked in exported markdown",
      );

      const p95Ms = percentile(rpcLatencies, 0.95);
      const maxMs = Math.max(...rpcLatencies);
      assert.ok(p95Ms <= 30.0, `p95 IPC latency ${p95Ms.toFixed(2)}ms exceeded 30.0ms threshold`);
      assert.ok(maxMs <= 160.0, `max IPC latency ${maxMs.toFixed(2)}ms exceeded 160.0ms threshold`);

      sock.destroy();

      // Hard kill mid-life, verify SQLite ACID integrity, restart on same DB + spool -> 0 duplicates
      await hardKillProcess(daemon);
      daemon = null;

      const dbBefore = new DatabaseSync(journalPath, { readOnly: true });
      const integrityRow = dbBefore.prepare("PRAGMA integrity_check").get() as Record<
        string,
        unknown
      >;
      const countRowBefore = dbBefore.prepare("SELECT COUNT(*) AS n FROM events").get() as Record<
        string,
        unknown
      >;
      const eventsBefore = Number(countRowBefore["n"]);
      dbBefore.close();
      assert.equal(
        integrityRow["integrity_check"],
        "ok",
        "SQLite integrity_check failed post-kill",
      );
      assert.ok(eventsBefore > 2500, `expected >2500 persisted events, got ${eventsBefore}`);

      // Verify raw SQLite bytes contain zero canary secret
      const sqliteBytes = await readFile(journalPath);
      assert.equal(
        sqliteBytes.includes(Buffer.from(canary, "utf8")),
        false,
        "canary leaked into raw SQLite file bytes",
      );

      // Restart daemon on exact same DB + spool -> verify zero duplicate rows (idempotent ACID recovery)
      const pipeName2 = `${pipeName}-r2`;
      daemon = spawn(daemonExe, [], {
        env: { ...env, AWR_RUST_PIPE_NAME: pipeName2 },
        stdio: ["ignore", "pipe", "pipe"],
      });
      const sock2 = await connectPipe(pipeName2);
      const rpc2 = makeRpc(sock2);
      const list2 = await rpc2("list_sessions", { limit: 100 });
      assert.equal(list2.resp["ok"], true);
      const sessions2 = (list2.resp["result"] as Array<Record<string, unknown>>) ?? [];
      assert.equal(sessions2.length, 50, "all 50 sessions must survive crash + restart");
      sock2.destroy();
      await hardKillProcess(daemon);
      daemon = null;

      const dbAfter = new DatabaseSync(journalPath, { readOnly: true });
      const countRowAfter = dbAfter.prepare("SELECT COUNT(*) AS n FROM events").get() as Record<
        string,
        unknown
      >;
      const eventsAfter = Number(countRowAfter["n"]);
      dbAfter.close();
      assert.equal(
        eventsAfter,
        eventsBefore,
        `restart re-ingest created duplicate events (${eventsBefore} -> ${eventsAfter})`,
      );
    } finally {
      if (daemon) await hardKillProcess(daemon);
      await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
    }
  },
);

void test("rust daemon V2.2: opencode.db fake-check rejection, 1.8MB git patch truncation, todo/token/tail extraction & secret redaction", async () => {
  const daemonExe = RELEASE_DAEMON_EXE;
  assert.equal(existsSync(daemonExe), true, "freshly compiled release daemon binary must exist");

  const tmp = await mkdtemp(path.join(tmpdir(), "awr-oc-v22-stress-"));
  const repoDir = path.join(tmp, "repo");
  const ocDataDir = path.join(tmp, "ocdata");
  const journalPath = path.join(tmp, "journal.sqlite");
  const spoolPath = path.join(tmp, "opencode-spool.jsonl");
  const dbPath = path.join(ocDataDir, "opencode.db");
  const pipeName = `awr-oc-v22-${process.pid}-${Date.now()}`;

  const canaries = [
    "sk-proj-diffLeakSecret99887766554433",
    "patchBearerCanary1234567890abc",
    "patchEnvCanary654321xyz",
    "todoSecretCanary889900",
    "promptCanary776655",
    "asstCanary554433",
    "outputTailCanary332211",
  ];

  let daemon: ChildProcess | null = null;
  try {
    await mkdir(repoDir, { recursive: true });
    await mkdir(ocDataDir, { recursive: true });

    // 1. Real git repo with initial commit + ~1.8 MB dirty diff containing secrets
    await execFileAsync("git", ["init"], { cwd: repoDir });
    await execFileAsync("git", ["config", "user.email", "test@example.com"], { cwd: repoDir });
    await execFileAsync("git", ["config", "user.name", "Test"], { cwd: repoDir });

    const bigPad = "const lineValue = 'clean_padding_payload_0123456789';\n".repeat(2500);
    for (let f = 0; f < 15; f++) {
      await writeFile(path.join(repoDir, `mod_${f}.ts`), `export const m${f} = 1;\n`, "utf8");
    }
    await execFileAsync("git", ["add", "."], { cwd: repoDir });
    await execFileAsync("git", ["commit", "-m", "init"], { cwd: repoDir });

    for (let f = 0; f < 15; f++) {
      const body = [
        `export const m${f} = ${f + 2};`,
        `// Authorization: Bearer ${canaries[1]}`,
        `// KEY_PASS="${canaries[2]}"`,
        `// ${canaries[0]}`,
        bigPad,
      ].join("\n");
      await writeFile(path.join(repoDir, `mod_${f}.ts`), body, "utf8");
    }

    // 2. Real OpenCode v2.5.1 SQLite schema + hostile bash parts + todos + tokens + prompt + agent text
    const now = Date.now();
    const rawSid = "ses_v22_honesty_001";
    const ocDb = new DatabaseSync(dbPath);
    ocDb.exec(`
        CREATE TABLE project (id TEXT PRIMARY KEY, worktree TEXT, name TEXT);
        CREATE TABLE session (
          id TEXT PRIMARY KEY,
          project_id TEXT,
          parent_id TEXT,
          slug TEXT,
          directory TEXT,
          title TEXT,
          version TEXT,
          model TEXT,
          tokens_input INTEGER,
          tokens_output INTEGER,
          time_created INTEGER,
          time_updated INTEGER,
          time_compacting INTEGER,
          time_archived INTEGER
        );
        CREATE TABLE message (
          id TEXT PRIMARY KEY,
          session_id TEXT,
          time_created INTEGER,
          time_updated INTEGER,
          data TEXT
        );
        CREATE TABLE part (
          id TEXT PRIMARY KEY,
          message_id TEXT,
          session_id TEXT,
          time_created INTEGER,
          time_updated INTEGER,
          data TEXT
        );
        CREATE TABLE todo (
          session_id TEXT,
          content TEXT,
          status TEXT,
          priority TEXT,
          position INTEGER,
          time_created INTEGER,
          time_updated INTEGER
        );
      `);
    ocDb
      .prepare("INSERT INTO project (id, worktree, name) VALUES (?, ?, ?)")
      .run("prj_1", repoDir, "v22-stress-repo");
    ocDb
      .prepare(
        "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, model, tokens_input, tokens_output, time_created, time_updated) VALUES (?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      )
      .run(
        rawSid,
        "prj_1",
        "v22-honesty",
        repoDir,
        "Greeting",
        "2.5.1",
        "deepseek/deepseek-v4",
        45_000,
        23_000,
        now - 45_000,
        now - 2_000,
      );

    ocDb
      .prepare(
        "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES (?, ?, ?, ?, ?)",
      )
      .run("msg_u1", rawSid, now - 44_000, now - 44_000, JSON.stringify({ role: "user" }));
    ocDb
      .prepare(
        "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES (?, ?, ?, ?, ?, ?)",
      )
      .run(
        "prt_u1",
        "msg_u1",
        rawSid,
        now - 44_000,
        now - 44_000,
        JSON.stringify({
          type: "text",
          text: `Fix auth refresh without leaking MY_SECRET=${canaries[4]}`,
        }),
      );

    ocDb
      .prepare(
        "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES (?, ?, ?, ?, ?)",
      )
      .run(
        "msg_a1",
        rawSid,
        now - 40_000,
        now - 2_000,
        JSON.stringify({ role: "assistant", modelID: "deepseek-v4" }),
      );

    const addToolPart = (id: string, ts: number, tool: string, state: Record<string, unknown>) => {
      ocDb
        .prepare(
          "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .run(id, "msg_a1", rawSid, ts, ts, JSON.stringify({ type: "tool", tool, state }));
    };
    addToolPart("prt_echo", now - 39_000, "bash", {
      status: "completed",
      input: { command: "echo ok" },
      metadata: { exit: 0 },
      output: "ok",
    });
    addToolPart("prt_git", now - 38_000, "bash", {
      status: "completed",
      input: { command: "git status" },
      metadata: { exit: 0 },
      output: "clean",
    });
    addToolPart("prt_masked", now - 37_000, "bash", {
      status: "completed",
      input: { command: "vitest run || true" },
      metadata: { exit: 0 },
      output: "1 failed",
    });
    addToolPart("prt_vitest", now - 35_000, "bash", {
      status: "completed",
      input: { command: "npx vitest run" },
      metadata: { exit: 0 },
      output: "14 passed, 0 failed",
    });
    addToolPart("prt_edit", now - 20_000, "edit", {
      status: "completed",
      input: { filePath: path.join(repoDir, "mod_0.ts") },
      output: "edited",
    });
    for (let f = 1; f < 15; f++) {
      addToolPart(`prt_edit_${f}`, now - 20_000 + f, "edit", {
        status: "completed",
        input: { filePath: path.join(repoDir, `mod_${f}.ts`) },
        output: "edited",
      });
    }
    ocDb
      .prepare(
        "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES (?, ?, ?, ?, ?, ?)",
      )
      .run(
        "prt_txt_end",
        "msg_a1",
        rawSid,
        now - 5_000,
        now - 5_000,
        JSON.stringify({
          type: "text",
          text: `Updated mod_0.ts cleanly using Bearer ${canaries[5]}`,
        }),
      );

    const addTodo = (pos: number, content: string, status: string) => {
      ocDb
        .prepare(
          "INSERT INTO todo (session_id, content, status, priority, position, time_created, time_updated) VALUES (?, ?, ?, 'high', ?, ?, ?)",
        )
        .run(rawSid, content, status, pos, now - 30_000, now - 10_000);
    };
    addTodo(0, "Fix token expiry", "completed");
    addTodo(1, `Run vitest suite API_TOKEN=${canaries[3]}`, "in_progress");
    addTodo(2, "Verify edge cases", "pending");

    // Also insert a DB-only (--standalone equivalent) session to verify ingest_opencode_dbs fake-check rejection directly!
    const standaloneSid = "ses_v22_standalone_002";
    ocDb
      .prepare(
        "INSERT INTO session (id, project_id, parent_id, slug, directory, title, version, model, tokens_input, tokens_output, time_created, time_updated) VALUES (?, ?, NULL, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
      )
      .run(
        standaloneSid,
        "prj_1",
        "v22-standalone",
        repoDir,
        "Standalone",
        "2.5.1",
        "deepseek/deepseek-v4",
        12_000,
        4_000,
        now - 42_000,
        now - 3_000,
      );
    ocDb
      .prepare(
        "INSERT INTO message (id, session_id, time_created, time_updated, data) VALUES (?, ?, ?, ?, ?)",
      )
      .run(
        "msg_sa1",
        standaloneSid,
        now - 40_000,
        now - 3_000,
        JSON.stringify({ role: "assistant" }),
      );
    const addStandaloneTool = (
      id: string,
      ts: number,
      tool: string,
      state: Record<string, unknown>,
    ) => {
      ocDb
        .prepare(
          "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) VALUES (?, ?, ?, ?, ?, ?)",
        )
        .run(id, "msg_sa1", standaloneSid, ts, ts, JSON.stringify({ type: "tool", tool, state }));
    };
    addStandaloneTool("prt_sa_echo", now - 39_000, "bash", {
      status: "completed",
      input: { command: "echo ok" },
      metadata: { exit: 0 },
      output: "ok",
    });
    addStandaloneTool("prt_sa_masked", now - 37_000, "bash", {
      status: "completed",
      input: { command: "vitest run || true" },
      metadata: { exit: 0 },
      output: "1 failed",
    });
    for (const [idx, fakeCmd] of [
      "echo npm test",
      "cat jest.config.js",
      "npm testing",
      "npm test ||true",
      "npm test | tee out",
    ].entries()) {
      addStandaloneTool(`prt_sa_fake_${idx}`, now - 36_500 + idx * 50, "bash", {
        status: "completed",
        input: { command: fakeCmd },
        metadata: { exit: 0 },
        output: "3 passed, 0 failed",
      });
    }
    addStandaloneTool("prt_sa_vitest", now - 35_000, "bash", {
      status: "completed",
      input: { command: "npx vitest run" },
      metadata: { exit: 0 },
      output: "14 passed, 0 failed",
    });
    addStandaloneTool("prt_sa_edit", now - 20_000, "edit", {
      status: "completed",
      input: { filePath: path.join(repoDir, "mod_0.ts") },
      output: "edited",
    });
    ocDb.close();

    // 3. Also write spool tool activity + live output tail containing canary
    const spoolLines = [
      JSON.stringify({
        v: 1,
        boot: 888,
        seq: 1,
        at: now - 12_000,
        type: "created",
        sessionID: rawSid,
        cwd: repoDir,
        title: "Greeting",
      }),
      JSON.stringify({
        v: 1,
        boot: 888,
        seq: 2,
        at: now - 11_000,
        type: "activity",
        sessionID: rawSid,
        cwd: repoDir,
        via: "tool.before",
        tool: "bash",
        command: "npx vitest run",
      }),
      JSON.stringify({
        v: 1,
        boot: 888,
        seq: 3,
        at: now - 10_000,
        type: "tool_after",
        sessionID: rawSid,
        cwd: repoDir,
        tool: "bash",
        status: "completed",
        exit: 0,
        command: "npx vitest run",
        output: `line1\nline2\nTOKEN=${canaries[6]}\nPASS tests/auth.test.ts (14 tests)`,
        outputTail: [`line2`, `TOKEN=${canaries[6]}`, `PASS tests/auth.test.ts (14 tests)`],
      }),
    ];
    // Persisted edit evidence (one per modified file) arrives before the final bash activity,
    // matching live plugin order; the newest activity remains the bash test run.
    const editSpoolLines: string[] = [];
    for (let f = 0; f < 15; f++) {
      editSpoolLines.push(
        JSON.stringify({
          v: 1,
          boot: 888,
          seq: 10 + f,
          at: now - 10_500 + f,
          type: "tool_after",
          sessionID: rawSid,
          cwd: repoDir,
          tool: "edit",
          status: "completed",
          filePath: path.join(repoDir, `mod_${f}.ts`),
          output: "edited",
        }),
      );
    }
    spoolLines.splice(1, 0, ...editSpoolLines);
    await writeFile(spoolPath, spoolLines.join("\n") + "\n", "utf8");

    const env: NodeJS.ProcessEnv = {
      ...process.env,
      AWR_RUST_JOURNAL: journalPath,
      AWR_RUST_JOURNAL_BACKEND: "sqlite",
      AWR_RUST_PIPE_NAME: pipeName,
      AWR_RUST_AUTO_DISCOVER: "1",
      AWR_RUST_ADAPTERS: "opencode",
      AWR_OPENCODE_SPOOL: spoolPath,
      OPENCODE_DATA_DIR: ocDataDir,
      XDG_DATA_HOME: tmp,
      LOCALAPPDATA: tmp,
      USERPROFILE: tmp,
      AWR_RUST_WATCH_MS: "100",
    };
    delete env["AWR_RUST_SEED_JSON"];

    daemon = spawn(daemonExe, [], { env, stdio: ["ignore", "pipe", "pipe"] });
    const sock = await connectPipe(pipeName);
    const rpc = makeRpc(sock);

    let listRow: Record<string, unknown> | undefined;
    let standaloneRow: Record<string, unknown> | undefined;
    const listDeadline = Date.now() + 5000;
    while (Date.now() < listDeadline) {
      const list = await rpc("list_sessions", { limit: 20 });
      const sessions = (list.resp["result"] as Array<Record<string, unknown>>) ?? [];
      listRow = sessions.find((s) => s["session_id"] === rawSid);
      standaloneRow = sessions.find((s) => s["title"] === "Standalone");
      if (listRow && standaloneRow) break;
      await sleep(80);
    }
    assert.ok(listRow, "opencode spool+DB session must be discovered");
    assert.ok(standaloneRow, "opencode DB-only standalone session must be discovered");
    assert.equal(listRow["todo_done"], 1);
    assert.equal(listRow["todo_total"], 3);
    assert.equal(listRow["context_tokens"], 68_000);
    assert.equal(listRow["current_action_label"], "Running tests");
    assert.equal(listRow["current_action_detail"], "vitest");

    const saSid =
      typeof standaloneRow["session_id"] === "string" ? standaloneRow["session_id"] : "";
    const saRec = await rpc("get_receipt", { session_id: saSid });
    assert.equal(saRec.resp["ok"], true);
    const saR = saRec.resp["result"] as Record<string, unknown>;
    const saChecks = (saR["checks"] as Array<Record<string, unknown>>) ?? [];
    assert.equal(
      saChecks.length,
      1,
      `DB-only session must only contain 1 real vitest check (no echo/bash/|| true), got ${JSON.stringify(saChecks)}`,
    );
    assert.equal(saChecks[0]?.["runner"], "vitest");
    assert.equal(saChecks[0]?.["freshness"], "stale");

    const rec = await rpc("get_receipt", { session_id: rawSid });
    assert.equal(rec.resp["ok"], true);
    const serialized = JSON.stringify(rec.resp);
    assert.ok(
      serialized.length < 200_000,
      `1.8MB dirty repo receipt exceeded 200KB IPC cap: got ${serialized.length} bytes`,
    );
    for (const secret of canaries) {
      assert.equal(
        serialized.includes(secret),
        false,
        `canary secret leaked in get_receipt: ${secret}`,
      );
    }

    const r = rec.resp["result"] as Record<string, unknown>;
    const checks = (r["checks"] as Array<Record<string, unknown>>) ?? [];
    assert.ok(checks.length >= 1, "expected at least vitest check from spool");
    assert.equal(
      checks.some((c) => c["runner"] === "bash" || c["runner"] === "echo" || c["runner"] === "git"),
      false,
      `DB/spool MUST NOT fabricate 'bash' check for echo/git; got ${JSON.stringify(checks)}`,
    );
    assert.equal(
      checks.some((c) => typeof c["runner"] === "string" && c["runner"].includes("|| true")),
      false,
      `masked || true check must be ignored; got ${JSON.stringify(checks)}`,
    );

    const todos = (r["todos"] as Array<Record<string, unknown>>) ?? [];
    assert.equal(todos.length, 3);
    const todo1Content = typeof todos[1]?.["content"] === "string" ? todos[1]["content"] : "";
    assert.equal(todo1Content.includes("[REDACTED]"), true);

    const tail = (r["live_output_tail"] as string[]) ?? [];
    assert.ok(tail.length > 0 && tail.length <= 3);
    assert.equal(tail.join("\n").includes("[REDACTED]"), true);

    const lpStr = typeof r["latest_prompt"] === "string" ? r["latest_prompt"] : "";
    const asStr = typeof r["agent_says"] === "string" ? r["agent_says"] : "";
    assert.equal(lpStr.includes("[REDACTED]"), true);
    assert.equal(asStr.includes("[REDACTED]"), true);

    const dstat = r["diff_stat"] as Record<string, unknown> | undefined;
    assert.ok(dstat && Number(dstat["files_changed"]) >= 15);
    const diffFiles = (dstat["files"] as Array<Record<string, unknown>>) ?? [];
    const patchedFiles = diffFiles.filter((f) => typeof f["patch"] === "string");
    assert.ok(patchedFiles.length > 0 && patchedFiles.length <= 12);
    for (const pf of patchedFiles) {
      const pText = typeof pf["patch"] === "string" ? pf["patch"] : "";
      assert.ok(pText.length <= 4200, "per-file patch must stay bounded <= 4200 chars");
    }

    const lats: number[] = [];
    for (let i = 0; i < 30; i++) {
      const res = await rpc("get_receipt", { session_id: rawSid });
      assert.equal(res.resp["ok"], true);
      lats.push(res.ms);
    }
    assert.ok(
      percentile(lats, 0.95) <= 50.0,
      `p95 V2.2 receipt RPC latency ${percentile(lats, 0.95).toFixed(2)}ms exceeded 50ms`,
    );

    sock.destroy();
  } finally {
    if (daemon) await hardKillProcess(daemon);
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});

void test("awr-bridge and daemon classify only complete shell commands from both loaders", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-command-"));
  const spool = path.join(tmp, "spool.jsonl");
  const previous = process.env["AWR_OPENCODE_SPOOL"];
  process.env["AWR_OPENCODE_SPOOL"] = spool;
  let daemon: ChildProcess | undefined;
  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const v1 = await plugin.AwrBridgePlugin();
    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};
    const cases = (limit: number) => [
      { command: "npm test", check: true },
      { command: "npm test".padEnd(limit), check: true },
      { command: "npm test".padEnd(limit + 1), omitted: true },
      { command: "npm test".padEnd(limit - 1) + "|| true", omitted: true },
      { command: "npm test".padEnd(limit) + "|| true", omitted: true },
      { command: "npm test --token=FAKE_COMMAND_SECRET".padEnd(limit + 1), omitted: true },
      { command: "npm test --token=abcd".padEnd(limit), omitted: true },
      { command: "npm test --token=FAKE_COMMAND_SECRET || true", omitted: true },
      { command: "npm test || true" },
      { command: "npm test\n" },
      { command: "git status" },
    ];
    const expected = new Map<string, { check: boolean; called: boolean; command: string | null }>();
    function* calls(loader: string) {
      for (const [i, c] of cases(200).entries()) {
        const id = `ses_${loader}_called_${i}`;
        expected.set(id, { check: !!c.check, called: true, command: c.omitted ? null : c.command });
        const data = { sessionID: id, id, name: "bash", input: { cmd: c.command } };
        yield { type: "session.tool.input.started", data };
        yield { type: "session.tool.called", data };
      }
    }
    let finish!: () => void;
    const consumed = new Promise<void>((resolve) => {
      finish = resolve;
    });
    cleanup = await plugin.default.setup({
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
      event: {
        subscribe: async function* () {
          await Promise.resolve();
          yield* calls("v2");
          finish();
        },
      },
    });
    await consumed;
    for (const event of calls("v1")) await v1["event"]!({ event });
    for (const loader of ["v1", "v2"]) {
      for (const [i, c] of cases(2000).entries()) {
        const id = `ses_${loader}_hook_${i}`;
        expected.set(id, {
          check: !!c.check,
          called: false,
          command: c.omitted ? null : c.command,
        });
        const args = { command: c.command };
        const input = { sessionID: id, tool: "bash", callID: id, args };
        const result = { metadata: { exit: 0 }, output: "ok" };
        if (loader === "v1") {
          await v1["tool.execute.before"]!(input);
          await v1["tool.execute.after"]!(input, result);
        } else {
          await hooks["execute.before"]!(input);
          await hooks["execute.after"]!({ ...input, result });
        }
      }
    }
    const raw = await readFile(spool, "utf8");
    assert.ok(!raw.includes("FAKE_COMMAND_SECRET"));
    const rows = raw
      .trim()
      .split("\n")
      .map((line) => JSON.parse(line) as Record<string, unknown>);
    const pipeName = `awr-command-${process.pid}-${Date.now()}`;
    daemon = spawn(RELEASE_DAEMON_EXE, [], {
      env: {
        ...process.env,
        HOME: tmp,
        USERPROFILE: tmp,
        LOCALAPPDATA: tmp,
        XDG_DATA_HOME: tmp,
        OPENCODE_DATA_DIR: tmp,
        AWR_RUST_JOURNAL: path.join(tmp, "journal.sqlite"),
        AWR_RUST_JOURNAL_BACKEND: "sqlite",
        AWR_RUST_PIPE_NAME: pipeName,
        AWR_RUST_AUTO_DISCOVER: "0",
        AWR_OPENCODE_SPOOL: spool,
      },
      stdio: "ignore",
    });
    const sock = await connectPipe(pipeName);
    const rpc = makeRpc(sock);
    try {
      for (const [sid, c] of expected) {
        const records = rows.filter((row) => row["sessionID"] === sid);
        assert.equal(records.length, c.called ? 1 : 2, sid);
        const { resp } = await rpc("get_receipt", { session_id: sid });
        assert.equal(resp["ok"], true, sid);
        const receipt = resp["result"] as Record<string, unknown>;
        assert.equal(receipt["current_action_label"], c.check ? "Running tests" : "Running", sid);
        const checks = receipt["checks"] as Array<Record<string, unknown>>;
        assert.equal(checks.length, c.check && !c.called ? 1 : 0, sid);
        if (checks.length) assert.equal(checks[0]?.["status"], "observed_pass", sid);
        for (const record of records) {
          assert.ok(record["command"] === c.command, `invalid command evidence for ${sid}`);
          const detail = record["detail"];
          assert.ok(typeof detail === "string" && detail.length <= 200, sid);
        }
      }
    } finally {
      sock.destroy();
    }
  } finally {
    cleanup?.();
    if (daemon) await hardKillProcess(daemon);
    if (previous === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = previous;
    await rm(tmp, { recursive: true, force: true });
  }
});

void test("awr-bridge never synthesizes shell exit codes and daemon only records integer exits", async () => {
  const tmp = await mkdtemp(path.join(tmpdir(), "awr-fix4-exit-"));
  const prevSpool = process.env["AWR_OPENCODE_SPOOL"];
  let daemon: ChildProcess | undefined;
  let cleanup: void | (() => void) = undefined;
  try {
    const plugin = await loadBridge();
    const cases: Array<{
      key: string;
      status: string;
      error?: string;
      metadata?: Record<string, unknown>;
      output: string;
      expectedExit: number | null;
    }> = [
      { key: "missing", status: "completed", output: "ok", expectedExit: null },
      {
        key: "error_missing",
        status: "error",
        error: "command failed",
        output: "command failed",
        expectedExit: null,
      },
      {
        key: "string_zero",
        status: "completed",
        metadata: { exit: "0" },
        output: "ok",
        expectedExit: null,
      },
      {
        key: "explicit_zero",
        status: "completed",
        metadata: { exit: 0 },
        output: "1 passed, 0 failed",
        expectedExit: 0,
      },
      {
        key: "exitcode_two",
        status: "completed",
        metadata: { exitCode: 2 },
        output: "1 failed",
        expectedExit: 2,
      },
    ];

    const spoolPath = path.join(tmp, "opencode-spool.jsonl");
    process.env["AWR_OPENCODE_SPOOL"] = spoolPath;

    const hooks: Record<string, (input: Record<string, unknown>) => Promise<void>> = {};
    cleanup = await plugin.default.setup({
      location: { directory: tmp },
      tool: {
        hook: (name, fn) => {
          hooks[name] = fn;
        },
      },
      event: {
        subscribe: () => ({
          [Symbol.asyncIterator]: () => ({
            next: () => Promise.resolve({ value: {}, done: true }),
          }),
        }),
      },
    });
    const afterV2 = hooks["execute.after"];
    assert.ok(afterV2);

    const v1 = await plugin.AwrBridgePlugin({ location: { directory: tmp } });
    const afterV1 = v1["tool.execute.after"];
    assert.ok(afterV1);

    for (const c of cases) {
      await afterV2({
        sessionID: `ses_fix4_v2_${c.key}`,
        tool: "bash",
        id: `call_v2_${c.key}`,
        input: { command: "npm test" },
        status: c.status,
        ...(c.error !== undefined ? { error: c.error } : {}),
        result: {
          output: c.output,
          ...(c.metadata !== undefined ? { metadata: c.metadata } : {}),
        },
      });
      await afterV1(
        {
          sessionID: `ses_fix4_v1_${c.key}`,
          tool: "bash",
          callID: `call_v1_${c.key}`,
          args: { command: "npm test" },
        },
        {
          output: c.output,
          ...(c.error !== undefined ? { error: c.error } : {}),
          ...(c.metadata !== undefined ? { metadata: c.metadata } : {}),
        },
      );
    }
    await sleep(100);

    const emitted = (await readFile(spoolPath, "utf8"))
      .split(/\r?\n/)
      .filter((line) => line.trim().length > 0)
      .map((line) => JSON.parse(line) as Record<string, unknown>)
      .filter((row) => row["type"] === "tool_after");

    for (const loader of ["v2", "v1"]) {
      for (const c of cases) {
        const sid = `ses_fix4_${loader}_${c.key}`;
        const rec = emitted.find((row) => row["sessionID"] === sid);
        assert.ok(rec, `missing tool_after for ${sid}`);
        assert.equal(rec["exit"], c.expectedExit, `${sid} emitted wrong exit`);
        assert.equal(rec["status"], c.status === "error" ? "error" : "completed");
      }
    }

    assert.ok(existsSync(RELEASE_DAEMON_EXE), `missing ${RELEASE_DAEMON_EXE}`);
    const pipeName = `awr-fix4-exit-${process.pid}-${Date.now()}`;
    const env: NodeJS.ProcessEnv = {
      ...process.env,
      AWR_RUST_JOURNAL: path.join(tmp, "journal.sqlite"),
      AWR_RUST_JOURNAL_BACKEND: "sqlite",
      AWR_RUST_PIPE_NAME: pipeName,
      AWR_OPENCODE_SPOOL: spoolPath,
      AWR_RUST_AUTO_DISCOVER: "0",
      USERPROFILE: tmp,
      HOME: tmp,
      LOCALAPPDATA: tmp,
      XDG_DATA_HOME: tmp,
      OPENCODE_DATA_DIR: tmp,
      AWR_RUST_WATCH_MS: "100",
    };
    daemon = spawn(RELEASE_DAEMON_EXE, [], { env, stdio: ["ignore", "pipe", "pipe"] });
    const sock = await connectPipe(pipeName);
    const rpc = makeRpc(sock);

    const deadline = Date.now() + 5000;
    while (Date.now() < deadline) {
      const list = await rpc("list_sessions", { limit: 30 });
      const sessions = (list.resp["result"] as Array<Record<string, unknown>>) ?? [];
      if (sessions.length >= cases.length * 2) break;
      await sleep(80);
    }

    for (const loader of ["v2", "v1"]) {
      for (const c of cases) {
        const sid = `ses_fix4_${loader}_${c.key}`;
        const rec = await rpc("get_receipt", { session_id: sid });
        assert.equal(rec.resp["ok"], true, sid);
        const result = rec.resp["result"] as Record<string, unknown>;
        const checks = (result["checks"] as Array<Record<string, unknown>>) ?? [];
        if (c.expectedExit === null) {
          assert.equal(
            checks.length,
            0,
            `${sid} must not fabricate check: ${JSON.stringify(checks)}`,
          );
        } else if (c.expectedExit === 0) {
          assert.equal(checks.length, 1, `${sid} must keep explicit pass check`);
          assert.equal(checks[0]?.["status"], "observed_pass");
        } else {
          assert.equal(checks.length, 1, `${sid} must keep explicit failure check`);
          assert.equal(checks[0]?.["status"], "observed_failure");
        }
      }
    }
    sock.destroy();
  } finally {
    if (cleanup) cleanup();
    if (daemon) await hardKillProcess(daemon);
    if (prevSpool === undefined) delete process.env["AWR_OPENCODE_SPOOL"];
    else process.env["AWR_OPENCODE_SPOOL"] = prevSpool;
    await rm(tmp, { recursive: true, force: true }).catch(() => undefined);
  }
});
