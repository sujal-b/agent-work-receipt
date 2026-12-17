import { evidenceLabel, freshnessLabel } from "./display.ts";
import type { ProjectedCheck, ReceiptProjection } from "./projection.ts";

function countText(value: number | null): string {
  return value === null ? "unknown" : String(value);
}

function checkLine(check: ProjectedCheck): string {
  const runner = check.runner ?? "unknown runner";
  const asserted = check.asserted ? " (agent-asserted)" : "";
  const sourceAt = check.source_at ?? "unknown";
  return (
    `- ${runner}${asserted}: ${evidenceLabel(check.status)}; ` +
    `freshness: ${freshnessLabel(check.freshness)}; ` +
    `source_at: ${sourceAt}; ` +
    `passed: ${countText(check.passed)}, failed: ${countText(check.failed)}, ` +
    `skipped: ${countText(check.skipped)}; ` +
    `rules: ${check.rule_ids.join(", ")}`
  );
}

function nextStepLine(projection: ReceiptProjection): string {
  if (projection.checks.some((check) => check.freshness === "stale")) {
    return "Next: review the later change and rerun relevant tests in your normal workflow.";
  }
  if (projection.checks.some((check) => check.status === "observed_failure")) {
    return "Next: review the observed failures above in your normal workflow.";
  }
  if (projection.checks.length === 0) {
    return "Next: run relevant checks in your normal workflow if needed.";
  }
  if (projection.checks.some((check) => check.status === "unclear")) {
    return "Next: review the unclear check result above in your normal workflow.";
  }
  return "Next: review the observed changes above in your normal workflow.";
}

export function generateHandoff(projection: ReceiptProjection, title: string): string {
  const safeTitle = title.replace(/[\r\n]+/g, " ").trim() || "Untitled";
  const lines: string[] = [];

  lines.push(`# ${safeTitle}`);
  lines.push("");
  lines.push(
    `Workspace: ${projection.workspace_label_hash ?? "unknown (no workspace association observed)"}`,
  );
  lines.push(`Session: ${projection.session_id}`);
  lines.push(`Revision: ${projection.revision}`);
  lines.push(`Lifecycle: ${projection.lifecycle} (${projection.lifecycle_certainty})`);
  lines.push(`Adapter health: ${projection.health}`);
  lines.push("");

  lines.push("## Observed changes");
  if (projection.changed_paths.length === 0) {
    lines.push("- Workspace delta: not observed (no git snapshot for this session).");
  } else {
    for (const path of projection.changed_paths) {
      lines.push(`- ${path}`);
    }
  }
  lines.push("");

  lines.push("## Checks");
  if (projection.checks.length === 0) {
    lines.push("- No check observed.");
  } else {
    for (const check of projection.checks) {
      lines.push(checkLine(check));
    }
  }
  lines.push("");

  lines.push("## Known failures");
  const failures = projection.checks.filter(
    (check) =>
      check.status === "observed_failure" ||
      (check.status === "stale" && check.failed !== null && check.failed > 0),
  );
  if (failures.length === 0) {
    lines.push("- None observed.");
  } else {
    for (const check of failures) {
      const runner = check.runner ?? "unknown runner";
      const sourceAt = check.source_at ?? "unknown";
      lines.push(
        `- ${runner}: ${evidenceLabel(check.status)} at ${sourceAt} (failed: ${countText(check.failed)})`,
      );
    }
  }
  lines.push("");

  lines.push("## Unknowns");
  if (projection.unknowns.length === 0) {
    lines.push("- None recorded.");
  } else {
    for (const unknown of projection.unknowns) {
      lines.push(`- ${unknown}`);
    }
  }
  lines.push("");

  lines.push("## Not evaluated");
  lines.push(
    "Not evaluated: no independent test run or task-correctness evaluation was performed.",
  );
  lines.push("");

  lines.push(nextStepLine(projection));

  return `${lines.join("\n")}\n`;
}
