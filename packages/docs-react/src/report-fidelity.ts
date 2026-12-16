import type { FidelityReport, FontMode } from "@f-office/docs";
import { DOCX_TYPE } from "./use-docs-exports.js";

/** Default public Fidelity Check submission endpoint. */
export const DEFAULT_FIDELITY_ENDPOINT = "https://f-office.org/api/checks";

/** Default F-Office version reported alongside in-app submissions. */
export const DEFAULT_F_OFFICE_VERSION = "0.10.0";

/** Visibility mode for a Fidelity Check submission. */
export type FidelityAccessMode = "private" | "public_link";

/** Snapshot of the open document and user input passed to `onReport` or submitted to Fidelity Check. */
export type ReportFidelityContext = {
  readonly name: string;
  readonly bytes: Uint8Array;
  readonly pageCount: number;
  readonly currentPage: number;
  readonly affectedPages: string;
  readonly note: string;
  readonly accessMode: FidelityAccessMode;
  readonly fidelity: FidelityReport | null;
  readonly target: string;
  readonly fonts: FontMode;
};

/** Result returned after creating a Fidelity Check via HTTP. */
export type ReportFidelityResult = {
  readonly id: string;
  readonly manageToken: string;
  readonly viewUrl: string;
  readonly manageUrl: string;
};

/** Configuration for in-app Fidelity Check reporting on `<DocsProvider>` and `<DocsApp />`. */
export type ReportFidelityOptions = {
  /** Submission API URL (default `"https://f-office.org/api/checks"`). */
  readonly endpoint?: string;
  /** Origin for opening the created check page (defaults to the origin of `endpoint`). */
  readonly checkUrlBase?: string;
  /** Initial visibility choice in the confirmation dialog (default `"private"`). */
  readonly defaultAccessMode?: FidelityAccessMode;
  /** F-Office version recorded with the submission. */
  readonly fOfficeVersion?: string;
  /** Optional custom handler overriding the default HTTP upload to Fidelity Check. */
  readonly onReport?: (context: ReportFidelityContext) => void | Promise<void>;
};

/** Prop value enabling, configuring, or disabling (`false`) in-app fidelity reporting. */
export type ReportFidelityProp = boolean | ReportFidelityOptions;

/** Normalized reporting configuration used internally by `<DocsProvider>` and `<DocsDialogs>`. */
export type ResolvedReportFidelity = {
  readonly endpoint: string;
  readonly checkUrlBase: string;
  readonly defaultAccessMode: FidelityAccessMode;
  readonly fOfficeVersion: string;
  readonly onReport:
    ((context: ReportFidelityContext) => void | Promise<void>) | undefined;
};

function originOf(url: string): string {
  try {
    return new URL(url).origin;
  } catch {
    return "https://f-office.org";
  }
}

/** Normalizes the `reportFidelity` prop, returning `null` when explicitly disabled (`false`). */
export function resolveReportFidelity(
  prop: ReportFidelityProp | undefined,
): ResolvedReportFidelity | null {
  if (prop === false) {
    return null;
  }
  const opts: ReportFidelityOptions =
    prop === undefined || prop === true ? {} : prop;
  const endpoint = opts.endpoint ?? DEFAULT_FIDELITY_ENDPOINT;
  const checkUrlBase = (opts.checkUrlBase ?? originOf(endpoint)).replace(
    /\/+$/,
    "",
  );
  return {
    endpoint,
    checkUrlBase,
    defaultAccessMode: opts.defaultAccessMode ?? "private",
    fOfficeVersion: opts.fOfficeVersion ?? DEFAULT_F_OFFICE_VERSION,
    onReport: opts.onReport,
  };
}

function parseErrorMessage(body: unknown, status: number): string {
  if (
    typeof body === "object" &&
    body !== null &&
    "message" in body &&
    typeof body.message === "string" &&
    body.message.trim().length > 0
  ) {
    return body.message;
  }
  return `Submission failed (HTTP ${status}).`;
}

function parseCreatedPayload(body: unknown): {
  id: string;
  manageToken: string;
} {
  if (typeof body !== "object" || body === null) {
    throw new Error("Unexpected response from Fidelity Check.");
  }
  const record = body as Record<string, unknown>;
  const id = typeof record["id"] === "string" ? record["id"].trim() : "";
  const manageToken =
    typeof record["manage_token"] === "string"
      ? record["manage_token"].trim()
      : "";
  if (id.length === 0 || manageToken.length === 0) {
    throw new Error("Fidelity Check response is missing id or manage_token.");
  }
  return { id, manageToken };
}

/** Uploads the open DOCX and user details to Fidelity Check and returns its clean and manage URLs. */
export async function submitFidelityCheck(
  config: ResolvedReportFidelity,
  context: ReportFidelityContext,
  fetchFn: typeof fetch = fetch,
): Promise<ReportFidelityResult> {
  const bytes = new Uint8Array(context.bytes);
  const docx = new File([bytes], context.name, { type: DOCX_TYPE });
  const form = new FormData();
  form.set("document", docx, context.name);
  form.set("f_office_version", config.fOfficeVersion);
  form.set("page_count", String(context.pageCount));
  form.set("affected_pages", context.affectedPages.trim());
  form.set("issue_note", context.note.trim());
  form.set("access_mode", context.accessMode);
  form.set("retention_policy", "delete_after_30_days");
  form.set(
    "diagnostics_json",
    JSON.stringify({
      target: context.target,
      fonts: context.fonts,
      fidelity: context.fidelity,
    }),
  );

  const response = await fetchFn(config.endpoint, {
    method: "POST",
    body: form,
  });
  let body: unknown;
  try {
    body = await response.json();
  } catch {
    body = null;
  }
  if (!response.ok) {
    throw new Error(parseErrorMessage(body, response.status));
  }
  const { id, manageToken } = parseCreatedPayload(body);
  const viewUrl = `${config.checkUrlBase}/check/${encodeURIComponent(id)}`;
  const manageUrl = `${viewUrl}#token=${encodeURIComponent(manageToken)}`;
  return { id, manageToken, viewUrl, manageUrl };
}
