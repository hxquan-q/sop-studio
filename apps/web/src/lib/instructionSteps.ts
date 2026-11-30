const STEP_MARKER = /(^|[\s。；;，,])(\d{1,2})、/u;

export function hasInstructionStepMarkers(text: string): boolean {
  return STEP_MARKER.test(text);
}

export function splitInstructionSteps(text: string): string[] {
  const trimmed = text.trim();
  const marker = new RegExp(STEP_MARKER.source, "gu");
  const matches = [...trimmed.matchAll(marker)];
  if (matches.length === 0) return [trimmed];

  return matches.map((match, index) => {
    const start = match.index! + match[0].length;
    const end = matches[index + 1]?.index ?? trimmed.length;
    return trimmed.slice(start, end).trim();
  }).filter(Boolean);
}
