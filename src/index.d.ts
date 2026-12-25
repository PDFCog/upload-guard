export type FileType = 'xlsx' | 'docx' | 'pptx' | 'pdf' | 'csv' | 'ole' | 'unknown';

export interface Issue {
  code: string;
  /** "block" makes the file unsafe, "warn" does not. */
  severity: 'block' | 'warn';
  message: string;
  /** The file inside the document where the problem is. */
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
  /** Original name of the upload. Needed for CSV, and to catch renamed files. */
  filename?: string;
  /** Issue codes to accept, such as "macro". */
  allow?: string[];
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

/** In Node, `input` may also be a file path. Elsewhere it may be a File, Blob or ArrayBuffer. */
export function checkFile(input: string | Uint8Array | ArrayBuffer | Blob, options?: CheckOptions): Promise<CheckResult>;

/** Browsers, Deno and Cloudflare Workers only: say where check.wasm is. */
export function init(wasm: WebAssembly.Module | BufferSource | URL | string): void;
