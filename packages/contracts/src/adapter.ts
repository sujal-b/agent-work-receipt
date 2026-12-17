import { z } from "zod";

import type { EventEnvelope } from "./envelope.ts";

export const DiscoveredSourceFileKindSchema = z.enum(["plain", "zstd"]);
export type DiscoveredSourceFileKind = z.infer<typeof DiscoveredSourceFileKindSchema>;

export const DiscoveredSourceFileSchema = z.object({
  path: z.string().min(1),
  kind: DiscoveredSourceFileKindSchema,
  size_bytes: z.number().int().nonnegative(),
  mtime_iso: z.string().min(1),
});
export type DiscoveredSourceFile = z.infer<typeof DiscoveredSourceFileSchema>;

export const AdapterCapabilitiesSchema = z.object({
  discovery: z.boolean(),
  session_identity: z.boolean(),
  workspace_association: z.boolean(),
  lifecycle: z.boolean(),
  file_changes: z.boolean(),
  check_evidence: z.boolean(),
  permission_wait: z.boolean(),
});
export type AdapterCapabilities = z.infer<typeof AdapterCapabilitiesSchema>;

export interface WorkAdapter {
  readonly adapter_id: "opencode";
  readonly adapter_version: string;
  discover(sourceHome: string): Promise<DiscoveredSourceFile[]>;
  parseFile(
    file: DiscoveredSourceFile,
    opts: { max_bytes_decompressed: number },
  ): Promise<EventEnvelope[]>;
  capabilities(): AdapterCapabilities;
}
