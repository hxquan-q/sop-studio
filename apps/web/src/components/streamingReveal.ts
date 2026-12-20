export const REVEAL_TICK_MS = 100;
export const REVEAL_CATCH_UP = 1.15;
export const REVEAL_CHARS_PER_SECOND = 120;

export type RevealPlan = { shown: string; done: boolean };

/** 把下标吸附到完整词元：不拆开英文单词，也不拆开代理对；中文按字断。 */
export function snapToTokenBoundary(text: string, index: number): number {
  const length = text.length;
  if (!Number.isFinite(index)) return 0;
  let at = Math.max(0, Math.min(length, Math.floor(index)));
  if (at <= 0 || at >= length) return at;
  const high = text.charCodeAt(at - 1);
  const low = text.charCodeAt(at);
  if (high >= 0xd800 && high <= 0xdbff && low >= 0xdc00 && low <= 0xdfff) at += 1;
  if (at >= length) return length;
  const word = /[A-Za-z0-9_]/;
  if (word.test(text[at - 1] ?? "") && word.test(text[at] ?? "")) {
    while (at < length && word.test(text[at] ?? "")) at += 1;
  }
  return at;
}

function escaped(text: string, at: number) {
  let slashes = 0;
  for (let i = at - 1; i >= 0 && text[i] === "\\"; i -= 1) slashes += 1;
  return slashes % 2 === 1;
}

/** 流式输出时藏起还没闭合的行内标记，避免半截 **、`、~~ 闪成字面符号。 */
export function holdBackUnclosedInline(text: string): string {
  if (!text) return text;
  let cut = text.length;
  const hold = (at: number) => {
    if (at >= 0 && at < cut) cut = at;
  };

  // 行内代码：成对的反引号才算闭合；围栏代码块里的反引号不计。
  const ticks = new Map<number, number[]>();
  let fence = false;
  for (let i = 0; i < text.length;) {
    if (text[i] !== "`") {
      i += 1;
      continue;
    }
    let run = 1;
    while (text[i + run] === "`") run += 1;
    const lineStart = i === 0 || text[i - 1] === "\n";
    if (lineStart && run >= 3) {
      fence = !fence;
      i += run;
      continue;
    }
    if (!fence) {
      const open = ticks.get(run) ?? [];
      if (open.length) open.pop();
      else open.push(i);
      ticks.set(run, open);
    }
    i += run;
  }
  for (const open of ticks.values()) for (const at of open) hold(at);

  // 成对强调标记。
  for (const marker of ["**", "__", "~~"]) {
    let open = -1;
    let from = 0;
    while (from < text.length) {
      const at = text.indexOf(marker, from);
      if (at === -1) break;
      if (!escaped(text, at)) open = open === -1 ? at : -1;
      from = at + marker.length;
    }
    if (open !== -1) hold(open);
  }

  // 单个 * 和 _，跳过成对标记与单词内的下划线。
  for (const ch of ["*", "_"]) {
    let open = -1;
    for (let i = 0; i < text.length; i += 1) {
      if (text[i] !== ch || escaped(text, i)) continue;
      let run = 1;
      while (text[i + run] === ch) run += 1;
      const start = i;
      i += run - 1;
      if (run !== 1) continue;
      if (ch === "_" && /[A-Za-z0-9]/.test(text[start - 1] ?? "") && /[A-Za-z0-9]/.test(text[start + 1] ?? "")) continue;
      open = open === -1 ? start : -1;
    }
    if (open !== -1) hold(open);
  }

  // 未闭合的链接文字。
  const lastOpen = text.lastIndexOf("[");
  const lastClose = text.lastIndexOf("]");
  if (lastOpen > lastClose) hold(lastOpen);
  else if (lastOpen !== -1 && lastClose > lastOpen) {
    const paren = text.indexOf("](", lastClose);
    if (paren !== -1 && text.indexOf(")", paren) === -1) hold(lastOpen);
  }

  return text.slice(0, cut);
}

export type PlanRevealInput = {
  shown: string;
  target: string;
  streaming: boolean;
  elapsedMs?: number;
  charsPerSecond?: number;
};

/**
 * 按 100ms 一帧规划下一帧显示多少：落后时按 1.15 倍追赶，仍在流式时藏未闭合行内标记，
 * 不再流式时立即显示全文。
 */
export function planReveal(input: PlanRevealInput): RevealPlan;
export function planReveal(shown: string, target: string, streaming: boolean, elapsedMs?: number, charsPerSecond?: number): RevealPlan;
export function planReveal(
  shownOrInput: string | PlanRevealInput,
  target?: string,
  streaming = false,
  elapsedMs = REVEAL_TICK_MS,
  charsPerSecond = REVEAL_CHARS_PER_SECOND,
): RevealPlan {
  const options: PlanRevealInput = typeof shownOrInput === "string"
    ? { shown: shownOrInput, target: target ?? "", streaming, elapsedMs, charsPerSecond }
    : { elapsedMs: REVEAL_TICK_MS, charsPerSecond: REVEAL_CHARS_PER_SECOND, ...shownOrInput };
  const full = options.target;
  const visible = options.shown;
  if (!options.streaming) return { shown: full, done: true };
  if (!full || !full.startsWith(visible)) return { shown: full, done: true };
  if (visible.length >= full.length) return { shown: visible, done: visible === full };

  const remaining = full.length - visible.length;
  const base = Math.max(1, (options.charsPerSecond ?? REVEAL_CHARS_PER_SECOND) * Math.max(1, options.elapsedMs ?? REVEAL_TICK_MS) / 1000);
  const step = remaining > base ? Math.ceil(base * REVEAL_CATCH_UP) : remaining;
  const boundary = snapToTokenBoundary(full, visible.length + step);
  let next = full.slice(0, Math.max(visible.length, boundary));
  const held = holdBackUnclosedInline(next);
  if (held.length >= visible.length) next = held;
  return { shown: next, done: next === full };
}
