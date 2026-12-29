export type FileType = 'xlsx' | 'docx' | 'pptx' | 'pdf' | 'csv' | 'ole' | 'unknown';

export type IssueCode =
  | 'activex' | 'check-failed' | 'corrupt' | 'csv-formula' | 'csv-formula-like' | 'dde-field' | 'duplicate-entry'
  | 'embedded-object' | 'encrypted' | 'external-content' | 'external-reference' | 'file-too-large' | 'hidden-content' | 'huge-range'
  | 'legacy-office' | 'macro' | 'path-traversal' | 'pdf-active-content' | 'pdf-javascript' | 'pdf-launch' | 'timeout'
  | 'too-many-entries' | 'type-mismatch' | 'unsafe-formula' | 'unsafe-link' | 'unsafe-name' | 'unsupported-type'
  | 'xml-entity' | 'zip-bomb';

export interface Issue {
  code: IssueCode;
  /** "block" makes the file unsafe, "warn" does not. */
  severity: 'block' | 'warn';
  message: string;
  /** The file inside the document where the problem is. Inside an embedded file it reads "outer > inner". */
  part?: string;
}

export interface Limits {
  maxFileBytes: number;
  maxEntryBytes: number;
  maxTotalBytes: number;
  maxEntries: number;
  maxRatio: number;
  maxRangeCells: number;
}

export interface CheckOptions {
  /** Original name of the upload. Needed for CSV, and to catch renamed files. A File supplies its own. */
  filename?: string;
  /** Issue codes to accept, such as "macro". */
  allow?: IssueCode[];
  limits?: Partial<Limits>;
  /** Node only. Check on a background thread. Default true. */
  thread?: boolean;
  /** Node only, with `thread`. Stop and block a check that takes longer. Default 10000. */
  timeoutMs?: number;
}

export interface CheckResult {
  safe: boolean;
  type: FileType;
  issues: Issue[];
}

export const DEFAULT_LIMITS: Readonly<Limits>;

/** Every code that can appear in `issues`. */
export const ISSUE_CODES: readonly IssueCode[];

/**
 * Check a file before a parser opens it. In Node, `input` may also be a file path.
 * Throws a TypeError for a wrong argument or option, never for a problem with the file.
 */
export function checkFile(input: string | Uint8Array | ArrayBuffer | Blob, options?: CheckOptions): Promise<CheckResult>;

export interface TextResult extends CheckResult {
  /** The text a person would see. Null for a PDF and for a file that is not safe. */
  text: string | null;
  /** True when the file holds more text than is returned (about 2 MB). */
  truncated: boolean;
}

/**
 * Check a file and, when it is safe, also return its visible text: hidden sheets,
 * slides and text are left out. Word, Excel, PowerPoint and CSV.
 */
export function extractText(input: string | Uint8Array | ArrayBuffer | Blob, options?: CheckOptions): Promise<TextResult>;

/** Browsers, Deno and Cloudflare Workers only: say where check.wasm is. */
export function init(wasm: WebAssembly.Module | BufferSource | URL | string): void;
