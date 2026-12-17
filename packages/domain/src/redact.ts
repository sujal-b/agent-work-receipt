const REDACT_SLICE_LIMIT = 16_384;

/**
 * Redacts common credentials, headers, URL passwords/tokens, PEM keys, and
 * KEY/TOKEN/SECRET/PASSWORD assignments using strictly bounded quantifiers so
 * adversarial 10 MB inputs cannot trigger catastrophic regex backtracking.
 */
export function redactSensitiveText(input: string): string {
  if (input.length === 0) return input;
  const bounded =
    input.length > REDACT_SLICE_LIMIT
      ? `${input.slice(0, REDACT_SLICE_LIMIT / 2)}\n… [truncated] …\n${input.slice(-(REDACT_SLICE_LIMIT / 2))}`
      : input;

  return bounded
    .replace(
      /-----BEGIN [A-Z0-9 ]{1,32}PRIVATE KEY-----[\s\S]{0,8192}?(?:-----END [A-Z0-9 ]{1,32}PRIVATE KEY-----|$)/g,
      "[REDACTED_PRIVATE_KEY]",
    )
    .replace(/(Authorization\s*:\s*(?:Bearer|Basic|Token)\s+)[^\s"'`\\]{1,512}/gi, "$1[REDACTED]")
    .replace(
      /(["']?Authorization["']?\s*[:=]\s*\\?["'](?:Bearer|Basic|Token)\s+)[^"'`\\]{1,512}/gi,
      "$1[REDACTED]",
    )
    .replace(/\b(Bearer\s+)[A-Za-z0-9._~+/=-]{8,512}/gi, "$1[REDACTED]")
    .replace(
      /([a-zA-Z][a-zA-Z0-9+.-]{0,16}:\/\/[^/\s:@"'`]{1,64}):([^@\s"'`]{1,256})@/g,
      "$1:[REDACTED]@",
    )
    .replace(
      /([?&](?:api_?key|token|access_token|secret|password|auth|sig|signature)=)[^&\s"'`]{1,512}/gi,
      "$1[REDACTED]",
    )
    .replace(
      /(\b[A-Z0-9_]{0,24}(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD|PWD)[A-Z0-9_]{0,12}\s*[=:]\s*)("[^"\r\n]{1,512}"|'[^'\r\n]{1,512}')/gi,
      '$1"[REDACTED]"',
    )
    .replace(
      /(\\?"[A-Za-z0-9_]{0,24}(?:apiKey|api_key|token|secret|password|passwd|authHeader|authorization)\\?"\s*:\s*\\?")[^"\\]{1,512}(\\?")/gi,
      "$1[REDACTED]$2",
    )
    .replace(
      /\b([A-Z0-9_]{0,24}(?:KEY|TOKEN|SECRET|PASSWORD|PASSWD|PWD)[A-Z0-9_]{0,12}\s*[=:]\s*)[^\s"'`;&|]{4,512}/gi,
      "$1[REDACTED]",
    )
    .replace(
      /\b(?:tf_sk_|sk-proj-|sk-[A-Za-z0-9]|ghp_|gho_|github_pat_|AKIA|AIza|fasfas-|xox[baprs]-)[A-Za-z0-9._-]{8,512}\b/g,
      "[REDACTED_KEY]",
    );
}
