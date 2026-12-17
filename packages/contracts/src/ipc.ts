import { z } from "zod";

import {
  AdapterHealthDtoSchema,
  AppStatusDtoSchema,
  ReceiptDtoSchema,
  SessionSummaryDtoSchema,
  SourceDtoSchema,
} from "./dtos.ts";
import type { ParseError } from "./enums.ts";

export const IPC_METHOD_VALUES = [
  "ping",
  "get_app_status",
  "list_sessions",
  "get_receipt",
  "list_sources",
  "get_adapter_health",
  "export_receipt_markdown",
  "delete_session",
  "delete_all_local_history",
] as const;
export const IpcMethodSchema = z.enum(IPC_METHOD_VALUES);
export type IpcMethod = z.infer<typeof IpcMethodSchema>;

export const IPC_MAX_LINE_BYTES = 1024 * 1024;

export const NoParamsSchema = z.strictObject({});
export type NoParams = z.infer<typeof NoParamsSchema>;

export const ListSessionsParamsSchema = z.strictObject({
  limit: z.number().int().min(1).max(200).optional(),
  cursor: z.string().min(1).optional(),
});
export type ListSessionsParams = z.infer<typeof ListSessionsParamsSchema>;

export const GetReceiptParamsSchema = z.strictObject({
  session_id: z.string().min(1),
});
export type GetReceiptParams = z.infer<typeof GetReceiptParamsSchema>;

export const GetAdapterHealthParamsSchema = z.strictObject({
  adapter_id: z.string().min(1),
});
export type GetAdapterHealthParams = z.infer<typeof GetAdapterHealthParamsSchema>;

export const ExportReceiptMarkdownParamsSchema = z.strictObject({
  session_id: z.string().min(1),
});
export type ExportReceiptMarkdownParams = z.infer<typeof ExportReceiptMarkdownParamsSchema>;

export const DeleteSessionParamsSchema = z.strictObject({
  session_id: z.string().min(1),
});
export type DeleteSessionParams = z.infer<typeof DeleteSessionParamsSchema>;

export const PingResultSchema = z.object({
  pong: z.literal(true),
  version: z.literal(1),
});
export type PingResult = z.infer<typeof PingResultSchema>;

export const GetAppStatusResultSchema = AppStatusDtoSchema;
export type GetAppStatusResult = z.infer<typeof GetAppStatusResultSchema>;

export const ListSessionsResultSchema = z.array(SessionSummaryDtoSchema);
export type ListSessionsResult = z.infer<typeof ListSessionsResultSchema>;

export const GetReceiptResultSchema = ReceiptDtoSchema;
export type GetReceiptResult = z.infer<typeof GetReceiptResultSchema>;

export const ListSourcesResultSchema = z.array(SourceDtoSchema);
export type ListSourcesResult = z.infer<typeof ListSourcesResultSchema>;

export const GetAdapterHealthResultSchema = AdapterHealthDtoSchema;
export type GetAdapterHealthResult = z.infer<typeof GetAdapterHealthResultSchema>;

export const ExportReceiptMarkdownResultSchema = z.object({
  markdown: z.string(),
});
export type ExportReceiptMarkdownResult = z.infer<typeof ExportReceiptMarkdownResultSchema>;

export const DeleteSessionResultSchema = z.object({
  deleted: z.boolean(),
});
export type DeleteSessionResult = z.infer<typeof DeleteSessionResultSchema>;

export const DeleteAllLocalHistoryResultSchema = z.object({
  deleted_events: z.number().int().nonnegative(),
});
export type DeleteAllLocalHistoryResult = z.infer<typeof DeleteAllLocalHistoryResultSchema>;

export const IpcRequestSchema = z.object({
  id: z.string().min(1),
  method: IpcMethodSchema,
  params: z.unknown().optional(),
});
export type IpcRequest = z.infer<typeof IpcRequestSchema>;

export const IpcRequestByMethodSchema = z.discriminatedUnion("method", [
  z.object({
    id: z.string().min(1),
    method: z.literal("ping"),
    params: NoParamsSchema.optional(),
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("get_app_status"),
    params: NoParamsSchema.optional(),
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("list_sessions"),
    params: ListSessionsParamsSchema.optional(),
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("get_receipt"),
    params: GetReceiptParamsSchema,
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("list_sources"),
    params: NoParamsSchema.optional(),
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("get_adapter_health"),
    params: GetAdapterHealthParamsSchema,
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("export_receipt_markdown"),
    params: ExportReceiptMarkdownParamsSchema,
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("delete_session"),
    params: DeleteSessionParamsSchema,
  }),
  z.object({
    id: z.string().min(1),
    method: z.literal("delete_all_local_history"),
    params: NoParamsSchema.optional(),
  }),
]);
export type IpcRequestByMethod = z.infer<typeof IpcRequestByMethodSchema>;

export const IpcErrorSchema = z.object({
  code: z.string().min(1),
  message: z.string(),
});
export type IpcError = z.infer<typeof IpcErrorSchema>;

export const IpcResponseSchema = z.discriminatedUnion("ok", [
  z.object({
    id: z.string().min(1),
    ok: z.literal(true),
    result: z.unknown(),
  }),
  z.object({
    id: z.string().min(1),
    ok: z.literal(false),
    error: IpcErrorSchema,
  }),
]);
export type IpcResponse = z.infer<typeof IpcResponseSchema>;
export type IpcSuccessResponse = Extract<IpcResponse, { ok: true }>;
export type IpcErrorResponse = Extract<IpcResponse, { ok: false }>;

export type ParseIpcRequestResult =
  | {
      ok: true;
      success: true;
      value: IpcRequestByMethod;
      data: IpcRequestByMethod;
      request: IpcRequestByMethod;
    }
  | { ok: false; success: false; error: ParseError };

export function parseIpcRequest(input: unknown): ParseIpcRequestResult {
  try {
    const result = IpcRequestByMethodSchema.safeParse(input);
    if (result.success) {
      return {
        ok: true,
        success: true,
        value: result.data,
        data: result.data,
        request: result.data,
      };
    }
    return {
      ok: false,
      success: false,
      error: {
        code: "invalid_ipc_request",
        message: "IPC request failed validation.",
        issues: result.error.issues.map((issue) => ({
          path: issue.path.join("."),
          message: issue.message,
          code: issue.code,
        })),
      },
    };
  } catch (err) {
    return {
      ok: false,
      success: false,
      error: {
        code: "invalid_ipc_request",
        message: "IPC request failed validation.",
        issues: [
          {
            path: "",
            message: err instanceof Error ? err.message : String(err),
            code: "parse_error",
          },
        ],
      },
    };
  }
}
