import { z } from "zod";

import type { ParseError } from "./enums.ts";

/**
 * OpenCode v2.5.1 REST + SSE contract derived from live captured responses and
 * /api/event streams on OpenCode CLI v2.5.1. Unknown fields are tolerated via
 * `.passthrough()` so newer patch releases do not break validation.
 */

export const OPENCODE_PINNED_VERSION = "2.5.1" as const;

export const OpenCodeModelRefSchema = z
  .object({
    id: z.string().min(1),
    providerID: z.string().min(1),
    variant: z.string().min(1).optional(),
  })
  .passthrough();
export type OpenCodeModelRef = z.infer<typeof OpenCodeModelRefSchema>;

export const OpenCodeLocationSchema = z
  .object({
    directory: z.string(),
  })
  .passthrough();
export type OpenCodeLocation = z.infer<typeof OpenCodeLocationSchema>;

export const OpenCodeTokensSchema = z
  .object({
    input: z.number().int().nonnegative(),
    output: z.number().int().nonnegative(),
    reasoning: z.number().int().nonnegative(),
    cache: z
      .object({
        read: z.number().int().nonnegative(),
        write: z.number().int().nonnegative(),
      })
      .passthrough(),
  })
  .passthrough();
export type OpenCodeTokens = z.infer<typeof OpenCodeTokensSchema>;

export const OpenCodeInfoSchema = z
  .object({
    version: z.string().min(1),
    pid: z.number().int().positive(),
    hostname: z.string().min(1),
    urls: z.array(z.string()),
    paths: z
      .object({
        tmp: z.string().optional(),
      })
      .passthrough(),
    capabilities: z.record(z.string(), z.boolean()),
  })
  .passthrough();
export type OpenCodeInfo = z.infer<typeof OpenCodeInfoSchema>;

export const OpenCodeErrorSchema = z
  .object({
    _tag: z.string().min(1),
    message: z.string(),
    kind: z.string().optional(),
    sessionID: z.string().optional(),
  })
  .passthrough();
export type OpenCodeError = z.infer<typeof OpenCodeErrorSchema>;

export const OpenCodeSessionTimeSchema = z
  .object({
    created: z.number().int().nonnegative(),
    updated: z.number().int().nonnegative(),
    busy: z.number().int().nonnegative().optional(),
    idle: z.number().int().nonnegative().optional(),
    viewed: z.number().int().nonnegative().optional(),
  })
  .passthrough();
export type OpenCodeSessionTime = z.infer<typeof OpenCodeSessionTimeSchema>;

export const OpenCodeSessionOutcomeSchema = z.enum(["succeeded", "failed", "interrupted"]);
export type OpenCodeSessionOutcome = z.infer<typeof OpenCodeSessionOutcomeSchema>;

export const OpenCodeSessionInfoSchema = z
  .object({
    id: z.string().min(1),
    projectID: z.string().min(1),
    parentID: z.string().min(1).optional(),
    agent: z.string().min(1).optional(),
    model: OpenCodeModelRefSchema.optional(),
    cost: z.number().nonnegative().optional(),
    tokens: OpenCodeTokensSchema.optional(),
    outcome: z.union([OpenCodeSessionOutcomeSchema, z.string().min(1)]).optional(),
    time: OpenCodeSessionTimeSchema,
    title: z.string(),
    location: OpenCodeLocationSchema.optional(),
    slug: z.string().optional(),
    version: z.string().optional(),
    subpath: z.string().optional(),
  })
  .passthrough();
export type OpenCodeSessionInfo = z.infer<typeof OpenCodeSessionInfoSchema>;

export const OpenCodeCursorSchema = z
  .object({
    previous: z.string().optional(),
    next: z.string().optional(),
  })
  .passthrough();
export type OpenCodeCursor = z.infer<typeof OpenCodeCursorSchema>;

export const OpenCodeSessionListResponseSchema = z
  .object({
    data: z.array(OpenCodeSessionInfoSchema),
    cursor: OpenCodeCursorSchema.optional(),
  })
  .passthrough();
export type OpenCodeSessionListResponse = z.infer<typeof OpenCodeSessionListResponseSchema>;

export const OpenCodeSessionDetailResponseSchema = z
  .object({
    data: OpenCodeSessionInfoSchema,
  })
  .passthrough();
export type OpenCodeSessionDetailResponse = z.infer<typeof OpenCodeSessionDetailResponseSchema>;

export const OpenCodeActiveSessionEntrySchema = z
  .object({
    type: z.string().min(1),
  })
  .passthrough();
export type OpenCodeActiveSessionEntry = z.infer<typeof OpenCodeActiveSessionEntrySchema>;

/**
 * `/api/session/active` returns a map keyed by sessionID (`{ data: {} }` when idle),
 * never an array.
 */
export const OpenCodeSessionActiveResponseSchema = z
  .object({
    data: z.record(z.string(), OpenCodeActiveSessionEntrySchema),
  })
  .passthrough();
export type OpenCodeSessionActiveResponse = z.infer<typeof OpenCodeSessionActiveResponseSchema>;

export const OpenCodeDiffItemSchema = z
  .object({
    file: z.string().min(1),
    patch: z.string(),
    additions: z.number().int().nonnegative(),
    deletions: z.number().int().nonnegative(),
    status: z.union([z.enum(["added", "modified", "deleted", "renamed"]), z.string().min(1)]),
  })
  .passthrough();
export type OpenCodeDiffItem = z.infer<typeof OpenCodeDiffItemSchema>;

export const OpenCodeSessionDiffResponseSchema = z
  .object({
    data: z.array(OpenCodeDiffItemSchema),
  })
  .passthrough();
export type OpenCodeSessionDiffResponse = z.infer<typeof OpenCodeSessionDiffResponseSchema>;

export const OpenCodeToolBlockStateSchema = z
  .object({
    status: z.union([z.enum(["running", "completed", "error"]), z.string().min(1)]),
    input: z.record(z.string(), z.unknown()).optional(),
    content: z.array(z.record(z.string(), z.unknown())).optional(),
    metadata: z.record(z.string(), z.unknown()).optional(),
  })
  .passthrough();

export const OpenCodeAssistantContentBlockSchema = z.discriminatedUnion("type", [
  z
    .object({
      type: z.literal("reasoning"),
      text: z.string().optional(),
      time: z.record(z.string(), z.number()).optional(),
    })
    .passthrough(),
  z
    .object({
      type: z.literal("text"),
      text: z.string(),
    })
    .passthrough(),
  z
    .object({
      type: z.literal("tool"),
      id: z.string().min(1),
      name: z.string().min(1),
      executed: z.boolean().optional(),
      state: OpenCodeToolBlockStateSchema,
      time: z.record(z.string(), z.number()).optional(),
    })
    .passthrough(),
]);
export type OpenCodeAssistantContentBlock = z.infer<typeof OpenCodeAssistantContentBlockSchema>;

export const OpenCodeMessageSchema = z.union([
  z
    .object({
      id: z.string().min(1),
      type: z.literal("user"),
      time: z.object({ created: z.number().int().nonnegative() }).passthrough(),
      text: z.string(),
      files: z.array(z.unknown()).optional(),
      agents: z.array(z.unknown()).optional(),
    })
    .passthrough(),
  z
    .object({
      id: z.string().min(1),
      type: z.literal("assistant"),
      time: z
        .object({
          created: z.number().int().nonnegative(),
          completed: z.number().int().nonnegative().optional(),
        })
        .passthrough(),
      agent: z.string().optional(),
      model: OpenCodeModelRefSchema.optional(),
      content: z.array(
        z.union([
          OpenCodeAssistantContentBlockSchema,
          z.object({ type: z.string() }).passthrough(),
        ]),
      ),
      finish: z.string().optional(),
      cost: z.number().nonnegative().optional(),
      tokens: OpenCodeTokensSchema.optional(),
    })
    .passthrough(),
  z
    .object({
      id: z.string().min(1),
      type: z.literal("idle"),
      time: z.object({ created: z.number().int().nonnegative() }).passthrough(),
      outcome: z.string().min(1),
    })
    .passthrough(),
  z
    .object({
      id: z.string().min(1),
      type: z.string().min(1),
      time: z.object({ created: z.number().int().nonnegative() }).passthrough().optional(),
    })
    .passthrough(),
]);
export type OpenCodeMessage = z.infer<typeof OpenCodeMessageSchema>;

export const OpenCodeSessionMessagesResponseSchema = z
  .object({
    data: z.array(OpenCodeMessageSchema),
    cursor: OpenCodeCursorSchema.optional(),
  })
  .passthrough();
export type OpenCodeSessionMessagesResponse = z.infer<typeof OpenCodeSessionMessagesResponseSchema>;

export const OpenCodeDataArrayResponseSchema = z
  .object({
    data: z.array(z.record(z.string(), z.unknown())),
  })
  .passthrough();
export type OpenCodeDataArrayResponse = z.infer<typeof OpenCodeDataArrayResponseSchema>;

export const OpenCodeDurableMetaSchema = z
  .object({
    aggregateID: z.string().min(1),
    seq: z.number().int().nonnegative(),
    version: z.number().int().nonnegative(),
  })
  .passthrough();
export type OpenCodeDurableMeta = z.infer<typeof OpenCodeDurableMetaSchema>;

export const OpenCodeSseEnvelopeBaseSchema = z
  .object({
    id: z.string().min(1),
    created: z.number().int().nonnegative().optional(),
    type: z.string().min(1),
    location: OpenCodeLocationSchema.optional(),
    metadata: z.record(z.string(), z.unknown()).optional(),
    durable: OpenCodeDurableMetaSchema.optional(),
    data: z.record(z.string(), z.unknown()),
  })
  .passthrough();
export type OpenCodeSseEnvelopeBase = z.infer<typeof OpenCodeSseEnvelopeBaseSchema>;

export const OpenCodeFormFieldOptionSchema = z
  .object({
    value: z.string(),
    label: z.string(),
    description: z.string().optional(),
  })
  .passthrough();

export const OpenCodeFormFieldSchema = z
  .object({
    key: z.string().min(1),
    title: z.string(),
    description: z.string().optional(),
    type: z.string(),
    options: z.array(OpenCodeFormFieldOptionSchema).optional(),
    custom: z.boolean().optional(),
  })
  .passthrough();

export const OpenCodeFormInfoSchema = z
  .object({
    id: z.string().min(1),
    sessionID: z.string().min(1),
    title: z.string(),
    metadata: z.record(z.string(), z.unknown()).optional(),
    fields: z.array(OpenCodeFormFieldSchema),
  })
  .passthrough();
export type OpenCodeFormInfo = z.infer<typeof OpenCodeFormInfoSchema>;

export const OpenCodeObservedSseEventSchema = z.discriminatedUnion("type", [
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("server.connected"),
    data: z.object({ stream: z.string().min(1) }).passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.created"),
    data: z
      .object({
        sessionID: z.string().min(1),
        projectID: z.string().min(1),
        parentID: z.string().min(1).optional(),
        title: z.string().optional(),
        agent: z.string().optional(),
        model: OpenCodeModelRefSchema.optional(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.renamed"),
    data: z.object({ sessionID: z.string().min(1), title: z.string() }).passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.archived"),
    data: z.object({ sessionID: z.string().min(1) }).passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.execution.started"),
    data: z.object({ sessionID: z.string().min(1) }).passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.execution.succeeded"),
    data: z.object({ sessionID: z.string().min(1) }).passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.execution.failed"),
    data: z
      .object({
        sessionID: z.string().min(1),
        error: z.object({ type: z.string().optional(), message: z.string() }).passthrough(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.step.started"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        agent: z.string().optional(),
        model: OpenCodeModelRefSchema.optional(),
        started: z.number().int().nonnegative().optional(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.step.ended"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        finish: z.string().optional(),
        tokens: OpenCodeTokensSchema.optional(),
        cost: z.number().nonnegative().optional(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.tool.input.started"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        id: z.string().min(1),
        name: z.string().min(1),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.tool.input.ended"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        id: z.string().min(1),
        text: z.string(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.tool.called"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        id: z.string().min(1),
        input: z.record(z.string(), z.unknown()),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.tool.progress"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        id: z.string().min(1),
        metadata: z.record(z.string(), z.unknown()).optional(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.tool.success"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        id: z.string().min(1),
        content: z.array(z.record(z.string(), z.unknown())).optional(),
        metadata: z.record(z.string(), z.unknown()).optional(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("session.tool.failed"),
    data: z
      .object({
        sessionID: z.string().min(1),
        assistantMessageID: z.string().min(1),
        id: z.string().min(1),
        error: z.object({ type: z.string().optional(), message: z.string() }).passthrough(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("shell.created"),
    data: z
      .object({
        info: z
          .object({
            id: z.string().min(1),
            status: z.string(),
            command: z.string(),
            cwd: z.string().optional(),
            metadata: z
              .object({
                sessionID: z.string().optional(),
                callID: z.string().optional(),
              })
              .passthrough()
              .optional(),
          })
          .passthrough(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("shell.exited"),
    data: z
      .object({
        id: z.string().min(1),
        exit: z.number().int(),
        status: z.string(),
      })
      .passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("form.created"),
    data: z.object({ form: OpenCodeFormInfoSchema }).passthrough(),
  }),
  OpenCodeSseEnvelopeBaseSchema.extend({
    type: z.literal("form.cancelled"),
    data: z
      .object({
        id: z.string().min(1),
        sessionID: z.string().min(1),
      })
      .passthrough(),
  }),
]);
export type OpenCodeObservedSseEvent = z.infer<typeof OpenCodeObservedSseEventSchema>;

export const OpenCodeAnySseEventSchema = z.union([
  OpenCodeObservedSseEventSchema,
  OpenCodeSseEnvelopeBaseSchema,
]);
export type OpenCodeAnySseEvent = z.infer<typeof OpenCodeAnySseEventSchema>;

export type OpenCodeParseResult<T> = { ok: true; value: T } | { ok: false; error: ParseError };

export function parseOpenCodeSseEvent(input: unknown): OpenCodeParseResult<OpenCodeAnySseEvent> {
  try {
    const parsed = OpenCodeAnySseEventSchema.safeParse(input);
    if (parsed.success) {
      return { ok: true, value: parsed.data };
    }
    return {
      ok: false,
      error: {
        code: "invalid_opencode_sse_event",
        message: "OpenCode SSE event failed contract validation.",
        issues: parsed.error.issues.map((issue) => ({
          path: issue.path.join("."),
          message: issue.message,
          code: issue.code,
        })),
      },
    };
  } catch (err) {
    return {
      ok: false,
      error: {
        code: "invalid_opencode_sse_event",
        message: "OpenCode SSE event failed contract validation.",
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
