import { mkdir, readFile, writeFile } from "node:fs/promises";
import path from "node:path";

import { getCloudflareContext } from "@opennextjs/cloudflare";

import type { QueryRunRecord } from "@/lib/types";

const dataDirectory = path.join(process.cwd(), ".data");
const runsPath = path.join(dataDirectory, "queryruns.json");

let pendingWrite: Promise<unknown> = Promise.resolve();

type QueryRunInput = Omit<QueryRunRecord, "id" | "created_at">;

type QueryStoreMode = "d1" | "local";

export function queryStoreMode(): QueryStoreMode {
  return process.env.NQL_QUERY_STORE === "local" ? "local" : "d1";
}

export function hasD1Binding(): boolean {
  return Boolean(getD1Binding({ required: false }));
}

export async function insertQueryRun(record: QueryRunInput): Promise<number> {
  const database = getD1Binding({ required: queryStoreMode() === "d1" });
  if (database) {
    return insertQueryRunD1(database, record);
  }

  return enqueueWrite(async () => {
    const records = await readRecords();
    const previousId = records.at(-1)?.id ?? 0;
    const id = previousId + 1;
    records.push({
      id,
      created_at: new Date().toISOString(),
      ...record,
    });
    await writeRecords(records);
    return id;
  });
}

export async function updateFeedback(runId: number, feedback: string): Promise<void> {
  const database = getD1Binding({ required: queryStoreMode() === "d1" });
  if (database) {
    await updateFeedbackD1(database, runId, feedback);
    return;
  }

  await enqueueWrite(async () => {
    const records = await readRecords();
    const record = records.find((candidate) => candidate.id === runId);
    if (!record) {
      throw new Error(`Unknown query run ${runId}`);
    }
    record.feedback = feedback;
    await writeRecords(records);
  });
}

async function insertQueryRunD1(database: D1Database, record: QueryRunInput): Promise<number> {
  const row = await database
    .prepare(
      "INSERT INTO queryrun "
      + "(query, result_json, error_kind, error_message, "
      + "error_span_start, error_span_end, "
      + "git_sha, ip, user_agent, client_id) "
      + "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) "
      + "RETURNING id",
    )
    .bind(
      record.query,
      record.result_json ?? null,
      record.error_kind ?? null,
      record.error_message ?? null,
      record.error_span_start ?? null,
      record.error_span_end ?? null,
      record.git_sha ?? null,
      record.ip ?? null,
      record.user_agent ?? null,
      record.client_id ?? null,
    )
    .first<{ id: number }>();

  if (typeof row?.id !== "number") {
    throw new Error("D1 insert did not return a query run id");
  }

  return row.id;
}

async function updateFeedbackD1(
  database: D1Database,
  runId: number,
  feedback: string,
): Promise<void> {
  await database.prepare("UPDATE queryrun SET feedback = ? WHERE id = ?").bind(feedback, runId).run();
}

function getD1Binding({ required }: { required: boolean }): D1Database | null {
  try {
    const context = getCloudflareContext();
    const env = context.env as CloudflareEnv;
    if (env.DB) {
      return env.DB;
    }
  } catch (error) {
    if (required) {
      throw error;
    }
  }

  if (required) {
    throw new Error(
      "D1 query store is enabled, but the Cloudflare DB binding is unavailable",
    );
  }

  return null;
}

async function readRecords(): Promise<QueryRunRecord[]> {
  try {
    const raw = await readFile(runsPath, "utf8");
    return JSON.parse(raw) as QueryRunRecord[];
  } catch (error) {
    if (error instanceof Error && "code" in error && error.code === "ENOENT") {
      return [];
    }
    throw error;
  }
}

async function writeRecords(records: QueryRunRecord[]): Promise<void> {
  await mkdir(dataDirectory, { recursive: true });
  await writeFile(runsPath, `${JSON.stringify(records, null, 2)}\n`, "utf8");
}

function enqueueWrite<T>(operation: () => Promise<T>): Promise<T> {
  const nextWrite = pendingWrite.then(operation, operation);
  pendingWrite = nextWrite.catch(() => undefined);
  return nextWrite;
}
