const BASE = "/api/studio/v2";

export interface CatalogPage {
  id: string;
  name: string;
  critical: boolean;
  stage: string;
}

export interface Product {
  id: string;
  name: string;
  pages: CatalogPage[];
}

export interface Source {
  workbook: string;
  sheet: string;
}

export interface PageDetail extends CatalogPage {
  steps: string[];
  params: string[];
  self_checks: string[];
  mutual_checks: string[];
  source: Source;
  panels: { index: number; callouts: number }[];
  revision: number;
  preview_url: string;
  baseline_url: string;
  draft_url: string;
}

export interface Proposal {
  id: string;
  revision: number;
  panel: number;
  description: string;
  from: string;
  to: string;
}

export interface ChatReply {
  reply: string;
  source: Source;
  proposal?: Proposal;
}

export class StudioApiError extends Error {
  constructor(message: string, readonly status: number) {
    super(message);
  }
}

export function errorText(error: unknown) {
  return error instanceof Error ? error.message : String(error);
}

async function request<T>(path: string, signal: AbortSignal, body?: object): Promise<T> {
  const response = await fetch(`${BASE}${path}`, {
    signal,
    cache: "no-store",
    ...(body && {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(body),
    }),
  });
  if (!response.ok) {
    const problem: { error?: string } | null = await response.json().catch(() => null);
    throw new StudioApiError(problem?.error || `请求失败（HTTP ${response.status}）`, response.status);
  }
  return response.json();
}

function pagePath(product: string, page: string) {
  return `/products/${encodeURIComponent(product)}/pages/${encodeURIComponent(page)}`;
}

function sameOriginUrl(value: string) {
  const url = new URL(value, window.location.origin);
  if (url.protocol !== window.location.protocol || url.origin !== window.location.origin) {
    throw new Error("SOP 预览和草稿必须来自当前站点");
  }
  return url.href;
}

async function readPage(path: string, signal: AbortSignal, body?: object) {
  const page = await request<PageDetail>(path, signal, body);
  return {
    ...page,
    preview_url: sameOriginUrl(page.preview_url),
    baseline_url: sameOriginUrl(page.baseline_url),
    draft_url: sameOriginUrl(page.draft_url),
  };
}

export async function getProducts(signal: AbortSignal) {
  return (await request<{ products: Product[] }>("/products", signal)).products;
}

export function getPage(product: string, page: string, signal: AbortSignal) {
  return readPage(pagePath(product, page), signal);
}

export function chat(product: string, page: string, message: string, revision: number, signal: AbortSignal) {
  return request<ChatReply>(`${pagePath(product, page)}/chat`, signal, { message, revision });
}

export function adopt(product: string, page: string, proposalId: string, revision: number, signal: AbortSignal) {
  return readPage(`${pagePath(product, page)}/adopt`, signal, { proposal_id: proposalId, revision });
}
