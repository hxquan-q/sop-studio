// Source: https://magicui.design/r/dot-pattern.json — MIT (Magic UI), static low-contrast variant.
export function DotPattern() {
  return (
    <svg className="agent-dot-pattern" aria-hidden width="100%" height="100%">
      <defs><pattern id="agent-dots" width="18" height="18" patternUnits="userSpaceOnUse"><circle cx="1" cy="1" r="1" /></pattern></defs>
      <rect width="100%" height="100%" fill="url(#agent-dots)" />
    </svg>
  );
}
