export interface ComposerTrigger {
  kind: "command" | "op";
  query: string;
  start: number;
}

const TRIGGER_BOUNDARY = /[\s([{,，;；:：!?！？]/u;

export function detectComposerTrigger(text: string, caret: number): ComposerTrigger | null {
  const prefix = text.slice(0, Math.max(0, Math.min(caret, text.length)));
  let candidate: ComposerTrigger | null = null;

  for (let index = 0; index < prefix.length; index += 1) {
    const char = prefix[index];
    if ((char !== "/" && char !== "@") || (index > 0 && !TRIGGER_BOUNDARY.test(prefix[index - 1]!))) {
      continue;
    }

    const query = prefix.slice(index + 1);
    if (char === "@" && /\s/u.test(query)) continue;
    candidate = { kind: char === "/" ? "command" : "op", query, start: index };
  }

  return candidate;
}
