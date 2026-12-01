export type Input = 'plain' | 'markdown' | 'html' | 'rich';
export type Output = Input | 'telegram';

export interface Converted {
  result: string;
  plain?: string;
  warnings: Record<string, number>;
}

export interface Rich extends Converted {
  plain: string;
}

export class PolymarkError extends Error {
  constructor(code: string, at?: number);
  readonly code: string;
  readonly at?: number;
}

export interface Polymark {
  readonly version: string;
  cast(text: string, from: Input, to: 'rich'): Rich;
  cast(text: string, from: Input, to: Output): Converted;
  clean(html: string): Rich;
}

export function load(module: WebAssembly.Module): Promise<Polymark>;
