import type { CheckOptions, CheckResult, TextResult } from './index.js';

export interface ToolDefinition {
  name: 'check_file' | 'check_file_base64' | 'read_visible_text';
  description: string;
  inputSchema: Record<string, unknown>;
}

/** The tools, in the shape the Model Context Protocol uses. */
export const tools: ToolDefinition[];
/** Tools in the shape of the Claude Messages API. */
export function anthropicTools(): { name: string; description: string; input_schema: Record<string, unknown> }[];
/** Tools in the shape of OpenAI-style chat completions. */
export function openaiTools(): {
  type: 'function';
  function: { name: string; description: string; parameters: Record<string, unknown> };
}[];
/** Run a tool call the model made and get the check result back. */
export function runTool(name: string, args: Record<string, unknown>, options?: CheckOptions): Promise<CheckResult | TextResult>;
